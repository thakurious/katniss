//! What is written beside a snapshot: `manifest.json`, `manifest.tsv` (for the shell), `units`, and a copy of
//! `rollback.sh`, the fallback that needs no Katniss binary.

use std::path::Path;

use crate::snapshot::Manifest;
use crate::store::Store;
use crate::Result;

/// `rollback.sh`: restores a snapshot's code parts with only `sh`, `cut`, `sha256sum`, `cp`, `mv`, `rm` and `systemctl`.
/// It does not restore the database and does not remove files a change added (`katniss heal restore` does both).
pub const ROLLBACK_SH: &str = r##"#!/bin/sh
# Katniss rollback (docs/SELF-CARE.md, D65): put a snapshot's binaries, units, config and QML back.
# Needs only sh, cut, sha256sum, cp, mv, rm and systemctl: it works when the katniss binary is what broke.
#
#   rollback.sh [SNAPSHOT-ID]     default: the id in last-good, else the newest snapshot
#
# KATNISS_SAFE   the store (default ~/.local/share/katniss/safe)
# KATNISS_NO_SYSTEMD=1   do not stop or start units (tests, a machine without a user session)
set -eu
SAFE=${KATNISS_SAFE:-$HOME/.local/share/katniss/safe}
id=${1:-}
if [ -z "$id" ]; then
  id=$(cat "$SAFE/last-good" 2>/dev/null || true)
  [ -n "$id" ] || id=$(ls -1 "$SAFE/snapshots" 2>/dev/null | tail -n 1)
fi
[ -n "$id" ] || { echo "rollback: there is no snapshot in $SAFE/snapshots" >&2; exit 2; }
dir=$SAFE/snapshots/$id
tsv=$dir/manifest.tsv
[ -f "$tsv" ] || { echo "rollback: there is no snapshot '$id' in $SAFE/snapshots" >&2; exit 2; }
TAB=$(printf '\t')

blob_of() { echo "$SAFE/blobs/$(echo "$1" | cut -c1-2)/$1"; }

# 1. every stored copy is whole, before anything is touched
bad=0
while IFS=$TAB read -r part sha mode path target; do
  [ "$part" = data ] && continue
  [ "$sha" = - ] && continue
  b=$(blob_of "$sha")
  if [ ! -f "$b" ] || [ "$(sha256sum "$b" | cut -d' ' -f1)" != "$sha" ]; then
    echo "rollback: the stored copy of $path is damaged; nothing was changed" >&2
    bad=1
  fi
done < "$tsv"
[ "$bad" = 0 ] || exit 3

# 2. stop what runs from these files
units=$(cat "$dir/units" 2>/dev/null || true)
if [ -z "${KATNISS_NO_SYSTEMD:-}" ] && [ -n "$units" ]; then
  # shellcheck disable=SC2086
  systemctl --user stop $units || true
fi

# 3. stage every file beside its place, then rename them all into place
while IFS=$TAB read -r part sha mode path target; do
  [ "$part" = data ] && continue
  mkdir -p "$(dirname "$path")"
  rm -f "$path.katniss-new"
  if [ "$sha" = - ]; then
    ln -s "$target" "$path.katniss-new"
  else
    cp "$(blob_of "$sha")" "$path.katniss-new"
    chmod "$mode" "$path.katniss-new"
  fi
done < "$tsv"
while IFS=$TAB read -r part sha mode path target; do
  [ "$part" = data ] && continue
  mv -f "$path.katniss-new" "$path"
done < "$tsv"

# 4. start again
if [ -z "${KATNISS_NO_SYSTEMD:-}" ]; then
  systemctl --user daemon-reload || true
  if [ -n "$units" ]; then
    # shellcheck disable=SC2086
    systemctl --user start $units || true
  fi
fi
echo "rollback: snapshot $id is back"
"##;

/// `manifest.tsv`: `part<TAB>sha256<TAB>mode<TAB>path<TAB>target`, `-` for a symlink's hash and mode.
pub fn tsv(m: &Manifest) -> String {
    let mut out = String::new();
    for f in &m.files {
        match &f.link {
            Some(t) => out.push_str(&format!("{}\t-\t-\t{}\t{t}\n", f.part.tag(), f.path)),
            None => out.push_str(&format!(
                "{}\t{}\t{:o}\t{}\t\n",
                f.part.tag(),
                f.sha256,
                f.mode,
                f.path
            )),
        }
    }
    out
}

pub(crate) fn write_snapshot_files(store: &Store, dir: &Path, m: &Manifest) -> Result<()> {
    store.write_atomic(&dir.join("units"), m.units.join(" ").as_bytes(), 0o600)?;
    store.write_atomic(&dir.join("manifest.tsv"), tsv(m).as_bytes(), 0o600)?;
    store.write_atomic(&dir.join("rollback.sh"), ROLLBACK_SH.as_bytes(), 0o700)?;
    store.write_atomic(
        &store.root.join("rollback.sh"),
        ROLLBACK_SH.as_bytes(),
        0o700,
    )?;
    // The manifest last: a snapshot exists only once it is whole.
    store.write_atomic(
        &dir.join("manifest.json"),
        serde_json::to_string_pretty(m)?.as_bytes(),
        0o600,
    )?;
    Ok(())
}
