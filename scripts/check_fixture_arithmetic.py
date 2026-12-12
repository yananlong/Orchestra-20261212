"""Check documented fixture arithmetic, not application behavior or live integrations."""

import json

from datetime import date
from decimal import Decimal
from pathlib import Path
import re

text = (Path(__file__).resolve().parents[1] / 'docs/demo-and-delivery.md').read_text()


def table_after(marker):
    section = text.split(marker, 1)[1]
    lines = section[section.index('|'):].splitlines()
    rows = []
    for line in lines:
        if not line.startswith('|'):
            break
        rows.append([cell.strip() for cell in line.strip('|').split('|')])
    headers = rows[0]
    return [dict(zip(headers, row)) for row in rows[2:]]


def amount(value):
    match = re.search(r'\b\d+\b', value)
    return int(match.group()) if match else None


portal = {r['Booking']: r for r in table_after('**Portal source inputs')}
procurement = {r['Booking']: r for r in table_after('**Procurement source inputs')}
oracle = {r['Booking']: r for r in table_after('**Expected answers, kept outside source inputs:**')}
assert set(portal) == set(procurement) == set(oracle) == {'4471', '4472', '4473', '4474', '4475'}
assert 'Due' not in next(iter(portal.values()))
assert 'Margin at A' not in next(iter(procurement.values()))
for booking, row in portal.items():
    po, expected = procurement[booking], oracle[booking]
    total, received = int(row['Total']), int(row['Received'])
    assert total - received == int(expected['Customer balance'])
    expected_date = row['Expected date']
    state = row['Settlement source status']
    due = ('settled' if state == 'settled' else
           'pending_due_unknown' if expected_date == 'unknown' else
           'pending_overdue' if date.fromisoformat(expected_date) < date(2026, 12, 12) else
           'pending_not_due')
    assert due == expected['Settlement due state'], (booking, due)
    agreed = int(po['Agreed'])
    invoice_a, invoice_b = amount(po['Invoice at A']), amount(po['Added at B'])
    for stage, invoice in [('A', invoice_a), ('B', invoice_b if invoice_b is not None else invoice_a)]:
        if state == 'settled' and received == total and invoice is not None:
            net = int(row['Net settlement'])
            assert net == total - int(row['Actual fee'])
            margin, kind = net - invoice, 'realized'
        else:
            margin, kind = total - int(row['Expected fee']) - (invoice if invoice is not None else agreed), 'projected'
        assert (margin, kind) == (int(expected[f'Margin at {stage}']), expected['Margin kind']), (booking, stage)

assert int(oracle['4471']['Margin at A']) - int(oracle['4471']['Margin at B']) == 4000
commission = table_after('**Rounding.**')
assert [(r['Agent'], r['Weight'], r['A cents · ESTIMATED'], r['B cents · HELD']) for r in commission] == [
    ('A1', '60%', '2040', '1800'), ('A2', '30%', '1020', '900'),
    ('A3', '10%', '340', '300'), ('A4', '0%', '0', '0'), ('Total', '100%', '3400', '3000')]
assert sum(int(r['A cents · ESTIMATED']) for r in commission[:-1]) == 3400
assert sum(int(r['B cents · HELD']) for r in commission[:-1]) == 3000
assert Decimal('0.1') * int(oracle['4471']['Margin at A']) == 3400
assert Decimal('0.1') * int(oracle['4471']['Margin at B']) == 3000

lines = table_after('**G1 source lines')
allocations = table_after('**Separate expected decision and allocation oracle')
assert 'Allocation ID' not in lines[0] and 'Allocated cents' not in lines[0]
assert [(r['Line'], int(r['Quantity']) * int(r['Unit price'])) for r in lines] == [('L1', 35000), ('L2', 50000)]
assert all(int(r['Quantity']) * int(r['Unit price']) == int(r['Line total']) for r in lines)
assert [(r['Line'], r['Allocation ID'].strip('`'), int(r['Allocated cents'])) for r in allocations[:-1]] == [
    ('L1', 'ALLOC-G1-L1-4473-v1', 35000), ('L2', 'ALLOC-G1-L2-4475-v1', 50000)]
assert sum(int(r['Line total']) for r in lines) == sum(int(r['Allocated cents']) for r in allocations[:-1]) == int(allocations[-1]['Allocated cents']) == 85000

display_pairs = re.findall(r'EUR\s+([\d,]+\.\d{2})[^`\n]*`(\d+)`\s*(?:EUR\s+)?cents', text)
assert len(display_pairs) >= 6
for display, cents in display_pairs:
    assert int(Decimal(display.replace(',', '')) * 100) == int(cents), (display, cents)
assert 4 * 27000 + 4000 == 112000
assert 112000 - 120000 == -8000 and 112000 - 118000 == -6000
contract = (Path(__file__).resolve().parents[1] / 'docs/api-contract.md').read_text()
examples = [json.loads(block) for block in re.findall(r'```json\s*\n(.*?)\n```', contract, re.S)]
order = next(example['order'] for example in examples if 'order' in example)
assert (order['total_cents'], order['received_cents'], order['balance_cents']) == (120000, 90000, 30000)
assert (order['invoice_cents'], order['agreed_cents'], order['discrepancy_cents']) == (84000, 80000, 4000)
assert (order['margin_cents'], order['commission']['pool_cents'], order['commission']['state']) == (30000, 3000, 'HELD')
assert [(entry['agent'], entry['weight_bps'], entry['amount_cents']) for entry in order['commission']['allocations']] == [
    ('A1', 6000, 1800), ('A2', 3000, 900), ('A3', 1000, 300), ('A4', 0, 0)]
print('Fixture arithmetic: five balances, settlement states and margins; commission pools and shares; G1 conservation; EUR conversions and API example passed.')
