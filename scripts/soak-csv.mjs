// Optional, offline post-processing for bench_desktop --soak. Only numeric
// fields from completed sample sequences may reach the CSV. Never echo input.
import { cpus } from 'node:os';

const rowsPerBin = 60; // one sample per 15 seconds
const numeric = [
  'elapsed_ms', 'awake_ms', 'segment', 'host_private', 'host_working_set',
  'host_handles', 'host_threads', 'gdi', 'user', 'host_cpu_ms', 'job_cpu_ms',
  'job_started', 'job_active', 'observed', 'sampled',
];
const optional = ['host_private_working_set', 'group_private_working_set'];

function check(condition) {
  if (!condition) throw new Error('invalid sample sequence');
}

function count(value) {
  return Number.isSafeInteger(value) && value >= 0;
}

function samples(text) {
  const result = [];
  let previous;
  for (const line of text.replace(/^\uFEFF/, '').split(/\r?\n/)) {
    if (!line.startsWith('sample ')) continue;
    const row = JSON.parse(line.slice(7));
    check(result.length < 720 * 4 + 4 && numeric.every(k => count(row[k])));
    // The first experimental meters lacked private working set counters.
    check(optional.every(k => row[k] == null || count(row[k])));
    check(row.segment <= 120 && row.observed > 0 && row.sampled <= row.observed);
    check(row.job_active > 0 && row.job_active <= row.job_started);
    if (row.group_private === null) {
      check(row.group_working_set === null && row.group_private_working_set == null);
    } else {
      check(row.observed === row.sampled && row.sampled === row.job_active);
      check(count(row.group_private) && row.group_private >= row.host_private);
      check(count(row.group_working_set) && row.group_working_set >= row.host_working_set);
      if (row.group_private_working_set != null) {
        check(row.group_private_working_set <= row.group_working_set &&
          row.host_private_working_set != null &&
          row.group_private_working_set >= row.host_private_working_set);
      }
    }
    if (row.host_private_working_set != null)
      check(row.host_private_working_set <= row.host_working_set);
    if (previous) {
      for (const key of ['job_started', 'job_cpu_ms', 'host_cpu_ms', 'segment'])
        check(row[key] >= previous[key]);
      const wall = row.elapsed_ms - previous.elapsed_ms;
      const awake = row.awake_ms - previous.awake_ms;
      check(wall > 0 && awake > 0);
      if (row.segment === previous.segment)
        check(Math.abs(wall - 15000) <= 2000 && Math.abs(wall - awake) <= 1000);
    }
    result.push(row);
    previous = row;
  }
  // Avoid treating an interrupted pipe or concatenated tests as a full run.
  const n = result.length - 4;
  check(n >= 4 && n % 4 === 0);
  check(result.every((r, i) => r.phase === (i < n ? 'live' : i < n + 2 ? 'minimized' : 'restored')));
  return result.slice(0, n);
}

function summarize(rows, processors) {
  const first = rows[0], last = rows.at(-1);
  const sorted = key => {
    const list = rows.map(r => r[key]).filter(Number.isFinite);
    return list.length * 5 >= rows.length * 4 ? list.sort((a, b) => a - b) : [];
  };
  const median = key => {
    const values = sorted(key);
    const mid = Math.floor(values.length / 2);
    if (values.length) return (values[mid] + values[(values.length - 1) >> 1]) / 2;
  };
  const mib = value => value == null ? null : +(value / 1048576).toFixed(3);
  const cpu = key => first === last ? null :
    +((last[key] - first[key]) / (last.awake_ms - first.awake_ms) * 100 / processors).toFixed(4);
  const group = sorted('group_private');
  const percentile = p => mib(group[Math.ceil(group.length * p) - 1]);
  return {
    segment: first.segment,
    from_s: Math.round(first.elapsed_ms / 1000), to_s: Math.round(last.elapsed_ms / 1000),
    awake_from_s: Math.round(first.awake_ms / 1000), awake_to_s: Math.round(last.awake_ms / 1000),
    samples: rows.length, complete: rows.filter(r => r.group_private != null).length,
    resident_complete: rows.filter(r => r.group_private_working_set != null).length,
    group_mib: mib(median('group_private')), p10_mib: percentile(0.10), p90_mib: percentile(0.90),
    private_working_set_mib: mib(median('group_private_working_set')),
    working_set_sum_mib: mib(median('group_working_set')), host_mib: mib(median('host_private')),
    host_resident_mib: mib(median('host_private_working_set')),
    handles: median('host_handles'), peak_handles: Math.max(...sorted('host_handles')),
    threads: median('host_threads'), gdi: median('gdi'), user: median('user'),
    active: median('job_active'), min_active: Math.min(...sorted('job_active')),
    max_active: Math.max(...sorted('job_active')), total_started: last.job_started,
    ['cpu_pct_of_' + processors]: cpu('job_cpu_ms'),
    ['host_cpu_pct_of_' + processors]: cpu('host_cpu_ms'),
  };
}

function csv(rows, processors) {
  const lines = [];
  for (let i = 0; i < rows.length;) {
    let end = i + 1;
    while (end < rows.length && end - i < rowsPerBin &&
           rows[end].segment === rows[i].segment) end++;
    const record = summarize(rows.slice(i, end), processors);
    if (!lines.length) lines.push(Object.keys(record).join(','));
    lines.push(Object.values(record).join(','));
    i = end;
  }
  return lines.join('\n') + '\n';
}

const args = process.argv.slice(2);
if (args.length && (args.length !== 2 || args[0] !== '--cpus' ||
    !/^[1-9][0-9]{0,4}$/.test(args[1]))) {
  console.error('用法为 bench_desktop --soak 60 | node scripts/soak-csv.mjs [--cpus 32]');
  process.exitCode = 2;
} else {
  try {
    let text = '';
    process.stdin.setEncoding('utf8');
    for await (const chunk of process.stdin) {
      check(text.length + chunk.length <= 6 * 1024 * 1024);
      text += chunk;
    }
    const processors = args.length ? Number(args[1]) : cpus().length;
    check(count(processors) && processors > 0);
    process.stdout.write(csv(samples(text), processors));
  } catch {
    console.error('没有完整的长测采样序列。请一次只传入一轮测试，保留 sample 行及末尾最小化和恢复的读数。');
    process.exitCode = 1;
  }
}
