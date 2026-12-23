#!/usr/bin/env bash
# Verifies a downloaded database backup, stores it, and deletes the old ones.
#
#   store-backup.sh BACKUP_DIR DOWNLOAD_DIR < SHA256_SUMS
#
# deploy.sh --backup calls this script. DOWNLOAD_DIR is a folder in BACKUP_DIR
# that holds only the new files. If the check fails, the script deletes and
# moves nothing. If it passes, the script moves the files to BACKUP_DIR and
# keeps the newest three backups there.
#
# A backup is stophammer-<UTC stamp>.db with its -wal and -shm files. The
# script touches no other file, and it does not read a subfolder. Thus a backup
# in BACKUP_DIR/keep/ always stays (docs/operations.md, "Local backups").
set -euo pipefail
export LC_ALL=C

keep_count=3
backup_dir="$1"
download_dir="$2"

(cd "${download_dir}" && sha256sum --strict -c -)
mv -n -- "${download_dir}"/* "${backup_dir}/"
rmdir -- "${download_dir}"

# The stamp has a fixed width, so the sequence of the names is the sequence of
# the times.
backups=()
for path in "${backup_dir}"/stophammer-*.db; do
    name="${path##*/}"
    if [[ -f "${path}" && "${name}" =~ ^stophammer-[0-9]{8}T[0-9]{6}Z\.db$ ]]; then
        backups+=("${name}")
    fi
done

for ((i = 0; i < ${#backups[@]} - keep_count; i++)); do
    echo "Deleting old backup ${backups[i]}"
    rm -f -- "${backup_dir}/${backups[i]}" "${backup_dir}/${backups[i]}-wal" \
        "${backup_dir}/${backups[i]}-shm"
done
