//! A connection listen-fire lends, as the byte stream tokio-postgres speaks over: `AsyncRead`,
//! `AsyncWrite`, and TLS started by the host on the same connection (`HostTls`). Every refusal the
//! host answers reaches the driver as an `io::Error` around `NetSaid`, the address taken out.

use tokio::io::ReadBuf;

#[cfg(target_arch = "wasm32")]
pub use connection::{Address, HostTls, Lent};

/// Bytes the host read that the driver has not taken yet: a read is asked for with room for
/// what the first poll's buffer could hold, and a later poll may bring a smaller buffer.
#[derive(Default)]
struct Unread {
    bytes: Vec<u8>,
    taken: usize,
}

impl Unread {
    fn is_empty(&self) -> bool {
        self.taken == self.bytes.len()
    }

    /// `bytes` kept, and as many of them handed over as `buf` has room for.
    fn keep(&mut self, bytes: Vec<u8>, buf: &mut ReadBuf<'_>) {
        *self = Unread { bytes, taken: 0 };
        self.hand_over(buf);
    }

    fn hand_over(&mut self, buf: &mut ReadBuf<'_>) {
        let fits = buf.remaining().min(self.bytes.len() - self.taken);
        buf.put_slice(&self.bytes[self.taken..self.taken + fits]);
        self.taken += fits;
    }
}

#[cfg(target_arch = "wasm32")]
mod connection {
    use std::future::Future;
    use std::io;
    use std::pin::Pin;
    use std::rc::Rc;
    use std::task::{Context, Poll, ready};

    use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
    use tokio_postgres::tls::{ChannelBinding, TlsConnect, TlsStream};

    use super::Unread;
    use crate::NetSaid;
    use crate::lf::module::net;

    type Boxed<T> = Pin<Box<dyn Future<Output = T>>>;

    /// The host's `read` takes at most this many bytes.
    const READ_BYTES: usize = 65_536;

    /// Where a connection goes, to take it out of what the host says.
    #[derive(Clone)]
    pub struct Address {
        pub host: String,
        pub port: u16,
    }

    impl Address {
        pub fn said(&self, text: String) -> NetSaid {
            NetSaid::reduced(&text, &self.host, self.port)
        }

        fn error(&self, text: String) -> io::Error {
            io::Error::other(self.said(text))
        }
    }

    pub struct Lent {
        conn: Rc<net::Connection>,
        address: Address,
        reading: Option<Boxed<Result<Vec<u8>, String>>>,
        unread: Unread,
        writing: Option<Boxed<Result<(), String>>>,
    }

    impl Lent {
        pub fn new(conn: net::Connection, address: Address) -> Self {
            Lent { conn: Rc::new(conn), address, reading: None, unread: Unread::default(), writing: None }
        }

        fn poll_written(&mut self, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
            if let Some(writing) = &mut self.writing {
                let done = ready!(writing.as_mut().poll(cx));
                self.writing = None;
                done.map_err(|text| self.address.error(text))?;
            }
            Poll::Ready(Ok(()))
        }
    }

    impl AsyncRead for Lent {
        fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
            let this = &mut *self;
            if !this.unread.is_empty() {
                this.unread.hand_over(buf);
                return Poll::Ready(Ok(()));
            }
            let reading = this.reading.get_or_insert_with(|| {
                let conn = this.conn.clone();
                let max = u32::try_from(buf.remaining().clamp(1, READ_BYTES)).unwrap_or(1);
                Box::pin(async move { conn.read(max).await })
            });
            let got = ready!(reading.as_mut().poll(cx));
            this.reading = None;
            let bytes = got.map_err(|text| this.address.error(text))?;
            this.unread.keep(bytes, buf);
            Poll::Ready(Ok(()))
        }
    }

    impl AsyncWrite for Lent {
        fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
            let this = &mut *self;
            ready!(this.poll_written(cx))?;
            let conn = this.conn.clone();
            let bytes = buf.to_vec();
            // Polled once here so the write starts: a caller may never flush (tokio-postgres's SSL
            // request is a bare `write_all`).
            let mut writing: Boxed<Result<(), String>> = Box::pin(async move { conn.write(bytes).await });
            match writing.as_mut().poll(cx) {
                Poll::Ready(done) => done.map_err(|text| this.address.error(text))?,
                Poll::Pending => this.writing = Some(writing),
            }
            Poll::Ready(Ok(buf.len()))
        }

        fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
            self.poll_written(cx)
        }

        fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
            self.poll_written(cx)
        }
    }

    impl TlsStream for Lent {
        fn channel_binding(&self) -> ChannelBinding {
            ChannelBinding::none()
        }
    }

    /// TLS by the host: `start-tls` on the same connection, the certificate checked against the
    /// URL's host.
    pub struct HostTls;

    impl TlsConnect<Lent> for HostTls {
        type Stream = Lent;
        type Error = io::Error;
        type Future = Boxed<io::Result<Lent>>;

        fn connect(self, stream: Lent) -> Self::Future {
            Box::pin(async move {
                stream.conn.start_tls(stream.address.host.clone()).await.map_err(|text| stream.address.error(text))?;
                Ok(stream)
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_read_larger_than_the_buffer_hands_over_what_fits_and_keeps_the_rest_for_the_next_poll() {
        let mut unread = Unread::default();
        let (mut small, mut rest) = ([0u8; 3], [0u8; 16]);
        let mut buf = ReadBuf::new(&mut small);
        unread.keep(b"abcdefg".to_vec(), &mut buf);
        assert_eq!(buf.filled(), b"abc");
        assert!(!unread.is_empty());
        let mut buf = ReadBuf::new(&mut rest);
        unread.hand_over(&mut buf);
        assert_eq!(buf.filled(), b"defg");
        assert!(unread.is_empty());
    }
}
