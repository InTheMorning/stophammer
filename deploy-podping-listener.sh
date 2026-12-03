#!/usr/bin/env bash
#
# Deploy the podping listener (podping-gossipwatcher) on the VPS from the
# image that GHCR builds for one commit, pinned by digest.
#
# A push to main of InTheMorning/podping-gossipwatcher builds the image
# ghcr.io/inthemorning/podping-gossipwatcher:sha-<commit>. This script waits
# for that tag, reads its digest, writes the pinned reference to
# STOPHAMMER_PODPING_IMAGE in the remote .env, and recreates
# podping-listener and the gossip crawler that reads its archive.
#
# Usage:
#   ./deploy-podping-listener.sh                 # HEAD of the local checkout
#   ./deploy-podping-listener.sh --commit 1c0c872
#   ./deploy-podping-listener.sh --commit 1c0c872 --yes
#
# Optional overrides:
#   VPS=user@example.org ./deploy-podping-listener.sh
#   VPS_DIR=/srv/stophammer ./deploy-podping-listener.sh
#   PODPING_SRC_DIR=~/src/podping-gossipwatcher ./deploy-podping-listener.sh
#
set -euo pipefail

LOCAL_DIR="$(cd "$(dirname "$0")" && pwd)"
# The repository holds no host and no folder of the VPS. A value in the
# environment has priority over the ignored file deploy.env.
VPS="${VPS:-}"
VPS_DIR="${VPS_DIR:-}"
if [[ -f "${LOCAL_DIR}/deploy.env" ]]; then
    env_vps="${VPS}"
    env_vps_dir="${VPS_DIR}"
    # shellcheck source=/dev/null
    source "${LOCAL_DIR}/deploy.env"
    VPS="${env_vps:-${VPS:-}}"
    VPS_DIR="${env_vps_dir:-${VPS_DIR:-}}"
fi

PODPING_SRC_DIR="${PODPING_SRC_DIR:-$(dirname "${LOCAL_DIR}")/podping-gossipwatcher}"
PODPING_IMAGE_REPO="${PODPING_IMAGE_REPO:-ghcr.io/inthemorning/podping-gossipwatcher}"
# The time to wait for the GHCR build of the commit, in seconds.
PODPING_WAIT_SECS="${PODPING_WAIT_SECS:-1200}"

usage() {
    cat >&2 <<'EOF'
usage: deploy-podping-listener.sh [--commit SHA] [--yes] [-h]

Deploy the GHCR image of one podping-gossipwatcher commit, pinned by digest,
as the podping-listener service on the VPS.

Options:
  --commit SHA  the commit to deploy. The default is HEAD of PODPING_SRC_DIR.
                Push the commit to main first. GHCR then builds sha-<commit>.
  --yes         do not ask before the first change on the VPS.
  -h, --help    show this help

Environment overrides:
  VPS                 SSH target
  VPS_DIR             remote Stophammer checkout
  PODPING_SRC_DIR     local podping-gossipwatcher checkout
  PODPING_IMAGE_REPO  image repository, ghcr.io/inthemorning/podping-gossipwatcher
  PODPING_WAIT_SECS   time to wait for the GHCR build, 1200 by default
EOF
}

commit=""
assume_yes=0
while [[ $# -gt 0 ]]; do
    case "$1" in
        --commit)
            [[ $# -ge 2 ]] || { usage; exit 1; }
            commit="$2"
            shift 2
            ;;
        --yes) assume_yes=1; shift ;;
        -h|--help) usage; exit 0 ;;
        *) usage; exit 1 ;;
    esac
done

if [[ -z "${VPS}" || -z "${VPS_DIR}" ]]; then
    echo >&2 "error: set VPS and VPS_DIR in deploy.env or in the environment."
    echo >&2 "       Copy deploy.env.example to deploy.env to start."
    exit 1
fi

if [[ -z "${commit}" ]]; then
    if [[ ! -d "${PODPING_SRC_DIR}/.git" ]]; then
        echo >&2 "error: no podping-gossipwatcher checkout at ${PODPING_SRC_DIR}"
        echo >&2 "       give --commit SHA, or set PODPING_SRC_DIR"
        exit 1
    fi
    commit="$(git -C "${PODPING_SRC_DIR}" rev-parse HEAD)"
fi
if [[ ! "${commit}" =~ ^[0-9a-f]{7,40}$ ]]; then
    echo >&2 "error: --commit needs a hexadecimal commit hash, not ${commit}"
    exit 1
fi
# docker/metadata-action tags each push to main with the 7-character hash.
short="${commit:0:7}"
tag="sha-${short}"

registry_host="${PODPING_IMAGE_REPO%%/*}"
registry_path="${PODPING_IMAGE_REPO#*/}"
accept="application/vnd.oci.image.index.v1+json, application/vnd.docker.distribution.manifest.list.v2+json, application/vnd.oci.image.manifest.v1+json, application/vnd.docker.distribution.manifest.v2+json"

# Prints the digest of ${tag}, or nothing when the tag does not exist yet.
# The package is public, so an anonymous pull token reads it.
read_digest() {
    local token
    token="$(curl -fsS "https://${registry_host}/token?scope=repository:${registry_path}:pull" \
        | sed -n 's/.*"token":"\([^"]*\)".*/\1/p')" || return 0
    curl -fsSI \
        -H "Authorization: Bearer ${token}" \
        -H "Accept: ${accept}" \
        "https://${registry_host}/v2/${registry_path}/manifests/${tag}" 2>/dev/null \
        | tr -d '\r' \
        | sed -n 's/^docker-content-digest: *//Ip'
}

echo ":: Waiting for ${PODPING_IMAGE_REPO}:${tag}"
digest=""
waited=0
while :; do
    digest="$(read_digest || true)"
    [[ -n "${digest}" ]] && break
    if (( waited >= PODPING_WAIT_SECS )); then
        echo >&2 "error: ${tag} did not come in ${PODPING_WAIT_SECS} seconds."
        echo >&2 "       Push ${short} to main of podping-gossipwatcher, and look at"
        echo >&2 "       the GHCR workflow of that repository."
        exit 1
    fi
    if (( waited == 0 )); then
        echo "   The tag does not exist yet. Examining again each 20 seconds."
    fi
    sleep 20
    waited=$(( waited + 20 ))
done

image="${PODPING_IMAGE_REPO}:${tag}@${digest}"
cat <<EOF
:: Image ${image}

This deploy changes the VPS:
- It writes STOPHAMMER_PODPING_IMAGE=${image} to ${VPS_DIR}/.env.
- It pulls the image and stops gossip and podping-listener.
- It starts podping-listener, then gossip, on the new image.

EOF
if [[ "${assume_yes}" -ne 1 ]]; then
    read -r -p "Continue? [y/N] " answer
    [[ "${answer}" == "y" || "${answer}" == "Y" ]] || { echo "Stopped. Nothing changed."; exit 1; }
fi

echo ":: Deploying podping listener to ${VPS}"
ssh "${VPS}" \
    VPS_DIR="${VPS_DIR}" \
    PODPING_IMAGE="${image}" \
    bash <<'REMOTE'
set -euo pipefail

if [[ ! -d "${VPS_DIR}" ]]; then
    echo >&2 "error: Stophammer directory not found: ${VPS_DIR}"
    exit 1
fi
cd "${VPS_DIR}"

echo "Pulling ${PODPING_IMAGE}..."
docker pull "${PODPING_IMAGE}"

echo "Pinning the image in .env..."
touch .env
tmp_env="$(mktemp)"
awk -v image_line="STOPHAMMER_PODPING_IMAGE=${PODPING_IMAGE}" '
    BEGIN { written = 0 }
    /^STOPHAMMER_PODPING_IMAGE=/ {
        if (written == 0) { print image_line; written = 1 }
        next
    }
    { print }
    END { if (written == 0) print image_line }
' .env > "${tmp_env}"
mv "${tmp_env}" .env

# The gossip crawler reads archive.db of the listener. Stop it first, so no
# reader holds the file while the listener starts again.
echo "Stopping gossip and podping-listener..."
docker compose stop gossip podping-listener

echo "Starting podping-listener..."
docker compose up -d --force-recreate --no-build podping-listener

echo "Starting gossip..."
docker compose up -d --no-build gossip

echo "Waiting 15 seconds before the state check..."
sleep 15
container_id="$(docker compose ps -q podping-listener)"
docker inspect "${container_id}" \
    --format 'podping-listener image={{.Config.Image}} running={{.State.Running}} restarts={{.RestartCount}} started={{.State.StartedAt}}'
running="$(docker inspect --format '{{.State.Running}} {{.RestartCount}}' "${container_id}")"
if [[ "${running}" != "true 0" ]]; then
    echo >&2 "error: podping-listener is not running, or it restarted (${running})."
    echo >&2 "       Read: docker compose logs --tail 100 podping-listener"
    exit 1
fi

docker compose ps podping-listener gossip
REMOTE

cat <<EOF
:: Done

Commit the same image as the default in docker-compose.yml:
  ${image}
EOF
