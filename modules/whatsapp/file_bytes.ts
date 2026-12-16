// Where a component stops: the engine redeems a file through a Node stream, and
// a media upload is a multipart body built with `FormData`. Both are made by
// `node_stream.ts`, which only the Node entry loads. The file bodies work will
// replace these with the host's own file door.

export const NO_FILE_BYTES_IN_A_COMPONENT = 'this module cannot move file bytes when it runs as a component yet, because only a Node process can hand a download through or build an upload.';
