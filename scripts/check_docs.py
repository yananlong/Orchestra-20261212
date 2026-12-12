"""Structural documentation checks only; this does not run Pecunia or providers."""

import json, re, sys, unicodedata
from collections import Counter
from pathlib import Path
from urllib.parse import unquote

root = Path(__file__).resolve().parents[1]
files = sorted([root / 'README.md', *root.glob('docs/*.md')])
errors = []
json_count = 0
links_count = 0

def without_fences(text):
    return re.sub(r'^```[^\n]*\n.*?^```\s*$', '', text, flags=re.M | re.S)

def anchors(text):
    seen = Counter()
    result = set()
    for line in without_fences(text).splitlines():
        m = re.match(r'^\s{0,3}#{1,6}\s+(.+?)(?:\s+#+)?\s*$', line)
        if not m:
            continue
        value = re.sub(r'<[^>]*>', '', m.group(1)).lower()
        value = ''.join(c for c in value if c in ' -_' or unicodedata.category(c)[0] in ('L', 'N', 'M'))
        value = value.replace(' ', '-')
        index = seen[value]
        seen[value] += 1
        result.add(value + (f'-{index}' if index else ''))
    return result

for file in files:
    text = file.read_text()
    for match in re.finditer(r'^```json\s*\n(.*?)^```\s*$', text, re.M | re.S):
        json_count += 1
        try:
            json.loads(match.group(1))
        except ValueError as exc:
            errors.append(f'{file.relative_to(root)}: invalid JSON: {exc}')
    for match in re.finditer(r'(?<!!)\[[^\]]+\]\(([^\s)]+)(?:\s+"[^"]*")?\)', without_fences(text)):
        dest = match.group(1)
        if re.match(r'^(https?://|mailto:)', dest):
            continue
        links_count += 1
        target, _, fragment = dest.partition('#')
        target = unquote(target)
        target_file = (file.parent / target).resolve() if target else file
        if not target_file.is_file():
            errors.append(f'{file.relative_to(root)}: missing target {dest}')
        elif fragment and unquote(fragment).lower() not in anchors(target_file.read_text()):
            errors.append(f'{file.relative_to(root)}: missing anchor {dest}')

for error in errors:
    print(error)
print(f'{len(files)} Markdown files; {json_count} JSON examples parsed; {links_count} local links checked; {len(errors)} errors')
sys.exit(bool(errors))
