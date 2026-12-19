import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import test from 'node:test';
import assert from 'node:assert/strict';

const script = fileURLToPath(new URL('soak-csv.mjs', import.meta.url));
const mib = 1024 * 1024;

function rows(n, gap = Infinity) {
  return Array.from({ length: n + 4 }, (_, i) => ({
    phase: i < n ? 'live' : i < n + 2 ? 'minimized' : 'restored',
    elapsed_ms: (i + 1) * 15000 + (i >= gap ? 3600000 : 0),
    awake_ms: (i + 1) * 15000, segment: Number(i >= gap),
    host_private: mib, host_working_set: mib, host_private_working_set: mib,
    host_handles: 90, host_threads: 4, gdi: 12, user: 10,
    host_cpu_ms: 100 * i, job_cpu_ms: 1500 * i,
    job_started: 7, job_active: 7, observed: 7, sampled: 7,
    group_private: (i + 1) * mib, group_working_set: 2 * mib,
    group_private_working_set: 2 * mib,
  }));
}

function convert(input, args = ['--cpus', '4']) {
  const result = spawnSync(process.execPath, [script, ...args], {
    input: 'private-marker,=1+1\r\n' + input.map(r => 'sample ' + JSON.stringify(r)).join('\r\n'),
    encoding: 'utf8',
  });
  assert.doesNotMatch(result.stderr + result.stdout, /private-marker|=1\+1/);
  return result;
}

function exportRows(input) {
  const result = convert(input);
  assert.equal(result.status, 0, result.stderr);
  const [header, ...lines] = result.stdout.trimEnd().split(/\r?\n/).map(line => line.split(','));
  return lines.map(cols => {
    assert.equal(cols.length, header.length);
    return Object.fromEntries(header.map((key, i) => [key, cols[i]]));
  });
}

test('one bin per 60 samples, including a short tail and excluding minimize/restore', () => {
  const input = rows(64);
  input[0].note = 'private-marker';
  const [head, tail] = exportRows(input);
  assert.equal(head.samples, '60');
  assert.equal(head.group_mib, '30.5');
  assert.equal(head.p10_mib, '6');
  assert.equal(head.p90_mib, '54');
  assert.equal(head.cpu_pct_of_4, '2.5');
  assert.equal(tail.samples, '4');
  assert.equal(tail.group_mib, '62.5');
  assert.equal(tail.to_s, '960');
});

test('split at a clock gap, never compute CPU from a single point', () => {
  const [a, b] = exportRows(rows(4, 1));
  assert.equal(a.cpu_pct_of_4, '');
  assert.equal(a.samples, '1');
  assert.equal(b.from_s, '3630');
  assert.equal(b.segment, '1');
  assert.equal(b.cpu_pct_of_4, '2.5');
});

test('missing counters are not zero and 80% is inclusive for each metric', () => {
  const input = rows(20);
  for (const row of input.slice(0, 5)) row.group_private_working_set = null;
  for (const row of input.slice(0, 4)) {
    row.sampled--;
    row.group_private = row.group_working_set = null;
  }
  const [record] = exportRows(input);
  assert.equal(record.complete, '16');
  assert.equal(record.resident_complete, '15');
  assert.equal(record.group_mib, '12.5');
  assert.equal(record.private_working_set_mib, '');
  input[4].group_private = input[4].group_working_set = null;
  const [partial] = exportRows(input);
  assert.equal(partial.group_mib, '');
  assert.equal(partial.p10_mib, '');
  assert.equal(partial.host_mib, '1');
});

test('reject incomplete, mixed, invalid or mislabeled samples without partial output', () => {
  const invalid = [[], rows(4).slice(0, 4), [...rows(4), ...rows(4)]];
  for (const bad of [{ sampled: 5 }, { host_handles: '=1+1' }, { phase: 'restored' },
    { host_private: -1 }, { job_cpu_ms: 0 }, { elapsed_ms: 60000 }]) {
    const input = rows(4);
    Object.assign(input[2], bad);
    invalid.push(input);
  }
  for (const input of invalid) {
    const result = convert(input);
    assert.equal(result.status, 1);
    assert.equal(result.stdout, '');
  }
  assert.equal(convert([], ['--cpus', '0']).status, 2);
});
