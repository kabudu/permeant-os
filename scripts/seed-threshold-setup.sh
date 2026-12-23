#!/usr/bin/env bash
# Pinned PyCryptodome wheel for the disposable Linux x86_64 hosts.
set -euo pipefail
umask 077
cd /home/ubuntu/seed
wheel="$(mktemp ./threshold.XXXXXXXX)"
trap 'rm -f "$wheel"' EXIT
curl -fsSL --retry 2 --max-time 90 -o "$wheel" \
  https://files.pythonhosted.org/packages/c8/a9/8862616a85cf450d2822dbd4fff1fcaba90877907a6ff5bc2672cafe42f8/pycryptodomex-3.23.0-cp37-abi3-manylinux_2_17_x86_64.manylinux2014_x86_64.whl
printf '%s  %s\n' f489c4765093fb60e2edafdf223397bc716491b2b69fe74367b70d6999257a5c "$wheel" | sha256sum -c -
python3 -m zipfile -e "$wheel" threshold-libs
PYTHONPATH=threshold-libs:scripts python3 -B -c 'import seed_four'
