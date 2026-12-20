#!/usr/bin/env bash
# Disposable Ubuntu DLAMI only. No source credentials or checkpoints.
set -euo pipefail
umask 077
cd /home/ubuntu/seed
if ! command -v cargo >/dev/null; then
  curl -fsSL https://sh.rustup.rs | sh -s -- -y --profile minimal
fi
export PATH=/home/ubuntu/.cargo/bin:$PATH
if [[ "${1:-}" == native ]]; then
  cargo build --locked --release -p permeant-cli --example seed_live
elif [[ "${1:-}" == adaptive ]]; then
  cargo build --locked --release -p permeant-cli --example seed_adaptive -p usxf-core --example seed_codec
else
  cargo build --locked --release -p usxf-core --example seed_codec
fi
scratch="$(mktemp -d /opt/dlami/nvme/permeant-seed.XXXXXXXX)"
export UV_CACHE_DIR="$scratch/cache"
if ! python3 -m pip --version; then
  curl -fsSL https://bootstrap.pypa.io/get-pip.py | python3 - --user
fi
python3 -m pip install --target "$scratch/bootstrap" uv
uv="$scratch/bootstrap/bin/uv"
"$uv" venv --python 3.12 "$scratch/venv"
ln -s "$scratch/venv" .venv
"$uv" pip install --python .venv/bin/python vllm==0.23.0
.venv/bin/python -B - <<'PY'
import sys
sys.path.insert(0, "scripts")
from seed_mlx import FILES, REVISION, PROFILE
from huggingface_hub import snapshot_download
from pathlib import Path
snapshot = snapshot_download(PROFILE["model"], revision=REVISION, allow_patterns=list(FILES))
Path(REVISION).symlink_to(snapshot, target_is_directory=True)
PY
