# Sourced by check-module.sh and publish-module.sh, after they set $root.
#
# program_for <release> prints the listen-fire to run as that release:
# LF_PROGRAMS when it is set (one program for every release), else
# .programs/<release>/bin/listen-fire, installed there the first time by the
# installer listen-fire publishes with that release, which checks the
# archive's checksum before it installs anything.
program_for() {
  local release="$1"
  if [ -n "${LF_PROGRAMS:-}" ]; then
    [ -x "$LF_PROGRAMS" ] || { echo "Expected LF_PROGRAMS to name a listen-fire program; found $LF_PROGRAMS, which is not a program." >&2; return 1; }
    echo "$LF_PROGRAMS"
    return 0
  fi
  [[ "$release" =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?$ ]] || {
    echo "Expected a listen-fire release to install, such as 0.16.5; found \"$release\" in programs.json. Name a release there, or set LF_PROGRAMS to the listen-fire program to use." >&2
    return 1
  }
  local prefix="$root/.programs/$release"
  if [ ! -x "$prefix/bin/listen-fire" ]; then
    local source="https://raw.githubusercontent.com/listen-fire/listen-fire/lf-v$release/scripts/dist/install.sh"
    local installer
    installer="$(mktemp "${TMPDIR:-/tmp}/lf-modules-install-XXXXXX")"
    if ! curl -fsSL -o "$installer" "$source"; then
      rm -f "$installer"
      echo "Expected the installer of listen-fire $release at $source; could not fetch it." >&2
      return 1
    fi
    if ! LF_VERSION="$release" LF_PREFIX="$prefix" sh "$installer" >&2; then
      rm -f "$installer"
      echo "Expected listen-fire $release to install into $prefix; the installer failed." >&2
      return 1
    fi
    rm -f "$installer"
  fi
  local said
  said="$("$prefix/bin/listen-fire" --version | head -n 1)"
  [ "$said" = "listen-fire $release" ] || { echo "Expected $prefix/bin/listen-fire to be listen-fire $release; it says \"$said\"." >&2; return 1; }
  echo "$prefix/bin/listen-fire"
}
