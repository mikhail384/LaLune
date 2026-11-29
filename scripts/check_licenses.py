#!/usr/bin/env python3
"""Проверяет, что SPDX-заголовки соответствуют NOTICE."""
import subprocess, sys
from pathlib import Path

# Файлы протокола CSQTT/CSQTTR: их лицензия отличается от Apache.
PROTOCOL_PREFIXES = (
    'Core/csqtt-link/',
    'Core/csqtt_decode.lua',
    'Core/SmartTunnel.lua',
)

def is_protocol(path: str) -> bool:
    return any(path == p or path.startswith(p) for p in PROTOCOL_PREFIXES)

tracked = subprocess.run(['git', 'ls-files'], capture_output=True, text=True, check=True).stdout.splitlines()
errors = []
for name in tracked:
    p = Path(name)
    if not p.is_file():
        continue
    try:
        head = p.read_text(encoding='utf-8', errors='ignore')[:2000]
    except OSError:
        continue
    if 'SPDX-License-Identifier' not in head:
        continue
    protocol = is_protocol(name)
    expected = 'PolyForm-Noncommercial-1.0.0' if protocol else 'Apache-2.0'
    wrong = 'Apache-2.0' if protocol else 'PolyForm-Noncommercial-1.0.0'
    if wrong in head:
        errors.append(f'{name}: ожидалось {expected}, найден {wrong}')

for e in errors:
    print(e, file=sys.stderr)
print(f'checked SPDX headers: {len(errors)} problem(s)')
sys.exit(1 if errors else 0)
