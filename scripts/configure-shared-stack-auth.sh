#!/usr/bin/env bash
set -euo pipefail

# Byron's pinned shared-stack dependency (@jethac/tools-frontend-stack and
# tools-frontend-host-tauri) comes from the private splatterfacegames/jethaforge
# repository. Scope the credential to that repository, never to all GitHub
# downloads. Mirrors Housecat's configure-shared-stack-auth.sh pattern.

if [[ -n "${BYRON_SHARED_STACK_READ_TOKEN:-}" ]]; then
  # Drop checkout's broad repo-scoped GITHUB_TOKEN extraheader so the
  # jethaforge-scoped credential below is the only Authorization sent.
  git config --local --unset-all http.https://github.com/.extraheader || true
  authorization=$(printf 'x-access-token:%s' "$BYRON_SHARED_STACK_READ_TOKEN" | base64 | tr -d '\r\n')
  echo "::add-mask::$authorization"
  for repository in https://github.com/splatterfacegames/jethaforge https://github.com/splatterfacegames/jethaforge.git; do
    git config --global "http.$repository.extraheader" "AUTHORIZATION: basic $authorization"
  done
  git config --global url.https://github.com/splatterfacegames/jethaforge.git.insteadOf \
    ssh://git@github.com/splatterfacegames/jethaforge.git
  exit 0
fi

if [[ -n "${BYRON_SHARED_STACK_DEPLOY_KEY:-}" ]]; then
  key_dir="${RUNNER_TEMP:?RUNNER_TEMP is required}/byron-shared-stack"
  if command -v cygpath >/dev/null 2>&1; then key_dir=$(cygpath -u "$key_dir"); fi
  mkdir -p "$key_dir"
  printf '%s\n' "$BYRON_SHARED_STACK_DEPLOY_KEY" > "$key_dir/id_ed25519"
  chmod 600 "$key_dir/id_ed25519"
  # GitHub's published Ed25519 key, verified through https://api.github.com/meta.
  printf '%s\n' 'github.com ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl' > "$key_dir/known_hosts"
  printf "GIT_SSH_COMMAND=ssh -i '%s/id_ed25519' -o IdentitiesOnly=yes -o StrictHostKeyChecking=yes -o UserKnownHostsFile='%s/known_hosts'\n" "$key_dir" "$key_dir" >> "${GITHUB_ENV:?GITHUB_ENV is required}"
  git config --global url.ssh://git@github.com/splatterfacegames/jethaforge.insteadOf \
    https://github.com/splatterfacegames/jethaforge
  exit 0
fi

echo '::error::Set BYRON_SHARED_STACK_DEPLOY_KEY to a read-only shared-stack deploy key, or BYRON_SHARED_STACK_READ_TOKEN to a credential with Contents: read access to splatterfacegames/jethaforge.'
exit 1
