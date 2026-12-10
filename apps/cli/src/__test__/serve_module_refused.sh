#!/bin/sh
# Stands in for serve-module where a test proves no Node process starts
# (`no_module_process.ts`): starting it fails the test by name.
echo "serve-module was started" >&2
exit 1
