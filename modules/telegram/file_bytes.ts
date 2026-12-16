// Where a component stops: the engine redeems a file through a Node stream,
// which only `node_stream.ts` makes, and only the Node entry loads it. The file
// bodies work will replace this with the host's own file door.

export const NO_FILE_BYTES_IN_A_COMPONENT = 'this module cannot move file bytes when it runs as a component yet, because only a Node process can hand a download through.';
