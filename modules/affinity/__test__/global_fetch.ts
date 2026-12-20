/** The global fetch as it stands when a request is sent: these tests replace it per test. */
export const globalFetch: typeof fetch = (input, init) => fetch(input, init);
