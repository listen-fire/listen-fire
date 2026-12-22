// The folders under modules/ that this repository releases. Every other module is
// released from a repository of its own: it is staged on npm there, from the file
// its own check tested, and npm takes a version once.
// It sits in scripts/release/ as plain data so both the release bundle
// (scripts/dist/build-modules-bundle.mjs) and the npm stage (npm-packages.mjs)
// import it with no dependency of their own.
export const releasedModules = ['web'];
