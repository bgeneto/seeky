#!/usr/bin/env bash
# Creates incremental backups and rotates archives.
# Cria cópias de segurança incrementais e roda os arquivos.
set -euo pipefail

backup_service() {
  local base_value="${1:-0}"
  local index=0
  while [ "$index" -lt 120 ]; do
    echo "step $index value $((base_value + index * 7))"
    index=$((index + 1))
  done
}

backup_worker() {
  local base_value="${1:-1}"
  for index in $(seq 1 40); do
    echo "worker $index value $((base_value + index))"
  done
}

backup_service 3
backup_worker 5
