#!/usr/bin/env bash
# Install apt packages on a GitHub-hosted Ubuntu runner, ignoring its third-party sources.
#
#   tooling/ci-apt/run.sh <package>...
#
# For CI runners only: it deletes files under /etc/apt.
#
# The runner image ships third-party apt sources this project does not consume: Google Chrome's has
# served a `Packages.gz` whose hash does not match its index, and Microsoft's breaks periodically.
# `apt-get update` exits 100 when *any* source fails, which aborted the install step and left every
# later step without sccache (issue #517). So drop the entries we do not use, then update and
# install unmasked -- a real failure of the Ubuntu archive, or of the packages themselves, still
# fails the job.
#
# Classification is per source *entry* -- a `deb`/`deb-src` line, or a deb822 stanza -- rather than
# per file, so a comment naming an Ubuntu host cannot rescue a third-party list, and a file carrying
# both an Ubuntu and a third-party stanza is rewritten rather than kept whole. An entry is Ubuntu's
# if its URI names this image's mirrorlist (`mirror+file:/etc/apt/apt-mirrors.txt`, resolving to
# azure.archive.ubuntu.com) or an `*.ubuntu.com` host; matching content rather than filenames keeps
# this correct wherever the entries live, `sources.list` or `sources.list.d/*.sources`.
#
# Sources are read through `sudo`, and awk's own failures are kept distinct from "no Ubuntu entry in
# this file", so a source that cannot be read is never guessed to be third-party and deleted.
# Nothing is modified until every file has been classified.
set -euo pipefail

if [ $# -eq 0 ]; then
  echo "usage: $0 <package>..." >&2
  exit 2
fi

# Print an apt source file with only Ubuntu's own entries; exit 10 if it had none.
# SC2016: `$0` is awk's, not the shell's; the program is single-quoted so it stays literal.
# shellcheck disable=SC2016
prune='
function ok(u) { u = tolower(u); return u ~ /apt-mirrors\.txt/ || u ~ /\/\/[a-z0-9._-]+\.ubuntu\.com/ }
function flush(  i) {
  if (n == 0) return
  if (uri == "" || ok(uri)) { for (i = 0; i < n; i++) print s[i]; if (uri != "") keep++ } else drop++
  n = 0; uri = ""
}
/^[ \t]*(deb|deb-src)[ \t]/ { flush(); if (ok($0)) { print; keep++ } else drop++; next }
/^[ \t]*$/ { flush(); print; next }
/^[ \t]*URIs:/ { uri = $0 }
{ s[n++] = $0 }
END { flush(); exit (keep > 0 ? 0 : 10) }'

work=$(mktemp -d)
ubuntu=0
for f in /etc/apt/sources.list /etc/apt/sources.list.d/*.list /etc/apt/sources.list.d/*.sources; do
  [ -f "$f" ] || continue
  out="$work/$(echo "$f" | tr / _)"
  rc=0
  # SC2024: only the read of "$f" needs root; "$out" is our own mktemp file.
  # shellcheck disable=SC2024
  sudo awk "$prune" "$f" > "$out" || rc=$?
  case "$rc" in
    0) ubuntu=$((ubuntu + 1)) ;;
    10) ;;
    *)
      echo "::error::could not read or classify $f (awk exit $rc); not guessing at it"
      exit 1
      ;;
  esac
  echo "$rc" > "$out.rc"
done

if [ "$ubuntu" -eq 0 ]; then
  # Classification recognised nothing as Ubuntu's -- a re-hosted archive, a renamed mirrorlist.
  # Prune nothing and carry on: that is exactly how these steps behaved before the guard existed,
  # whereas failing here would turn one runner-image change into a total outage across every job. A
  # genuinely unreachable archive, or a missing package, still fails loudly at the unmasked
  # `update`/`install` below.
  echo "::warning::no Ubuntu apt source recognised; standing down and leaving sources as they are"
else
  for f in /etc/apt/sources.list /etc/apt/sources.list.d/*.list /etc/apt/sources.list.d/*.sources; do
    [ -f "$f" ] || continue
    out="$work/$(echo "$f" | tr / _)"
    if [ "$(cat "$out.rc")" = 10 ]; then
      echo "removing third-party source $f"
      sudo rm -f "$f"
    elif sudo cmp -s "$out" "$f"; then
      echo "keeping $f"
    else
      echo "dropping third-party entries from $f"
      sudo rm -f "$f"
      sudo cp "$out" "$f"
    fi
  done
fi

sudo apt-get update
sudo apt-get install -y "$@"
