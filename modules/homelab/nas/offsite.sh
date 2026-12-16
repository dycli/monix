# Mirror the local AES-256 encrypted Restic repository off-site to Google Drive.
# The generated wrapper supplies `offsite_rclone_config` and runtime tools.
[[ $EUID == 0 ]] || { echo 'Run as root.' >&2; exit 1; }
umask 077

# Serialize concurrent offsite runs without holding nas-backup.lock during
# multi-hour uploads.
exec 9>/run/lock/nas-backup-offsite.lock
flock -n 9 || { echo 'nas-backup-offsite is already running; skipping.' >&2; exit 0; }

# Wait briefly if local nas-backup or maintenance holds its lock, then release
# immediately before uploading so nightly local backups are never blocked.
exec 8>/run/lock/nas-backup.lock
if ! flock -s -w 600 8; then
  echo 'nas-backup holds /run/lock/nas-backup.lock; skipping offsite sync until next run.' >&2
  exit 0
fi
exec 8>&-

# Guard against wiping the remote on a missing, unmounted, or wrong disk.
mountpoint -q /srv/backup
[[ $(findmnt -nro SOURCE -M /srv/backup) == "$(readlink -f /dev/disk/by-id/ata-ST8000DM004-2U9188_ZR12D48Y-part1)" ]]
[[ -f /srv/backup/restic/config ]] || { echo 'missing /srv/backup/restic/config' >&2; exit 1; }
[[ -d /srv/backup/restic/data ]] || { echo 'missing /srv/backup/restic/data' >&2; exit 1; }
shopt -s nullglob
snapshots=(/srv/backup/restic/snapshots/*)
shopt -u nullglob
((${#snapshots[@]} > 0)) || { echo 'no snapshots in /srv/backup/restic/snapshots; refusing to sync' >&2; exit 1; }

# Maintain a root-only writable rclone.conf copy so rclone can persist
# refreshed OAuth access tokens while rotated agenix secrets still take effect.
[[ -r $offsite_rclone_config ]] || { echo "missing rclone config at $offsite_rclone_config" >&2; exit 1; }
install -d -m 0700 /var/lib/nas
work_conf=/var/lib/nas/gdrive-rclone.conf
sha_file=/var/lib/nas/gdrive-rclone.conf.src-sha256
src_sha=$(sha256sum "$offsite_rclone_config" | cut -d' ' -f1)
cur_sha=$(cat "$sha_file" 2>/dev/null || true)
if [[ ! -f $work_conf || $src_sha != "$cur_sha" ]]; then
  install -m 0600 "$offsite_rclone_config" "$work_conf.tmp"
  mv "$work_conf.tmp" "$work_conf"
  printf '%s\n' "$src_sha" > "$sha_file.tmp"
  mv "$sha_file.tmp" "$sha_file"
fi

rc=0
rclone sync /srv/backup/restic gdrive:water-restic \
  --config "$work_conf" \
  --fast-list \
  --transfers 4 \
  --checkers 8 \
  --tpslimit 8 \
  --max-transfer 700G \
  --cutoff-mode soft \
  --drive-stop-on-upload-limit \
  --stats 5m \
  --stats-one-line || rc=$?

# rclone exit code 8 = TransferExceeded (--max-transfer soft cutoff reached
# cleanly below Google Drive's 750 GB/day cap; remaining data resumes next run).
if ((rc == 8)); then
  echo 'nas-backup-offsite: daily 700G transfer cap reached cleanly; remaining files will resume on the next run.'
  exit 0
fi
exit "$rc"
