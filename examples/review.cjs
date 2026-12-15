'use strict';

// taskfoot run --label review-75 -- node.exe .\examples\review.cjs
// Local synthetic file lengths only. The .tar.gz is not a real archive.
const fs = require('node:fs');
const path = require('node:path');
const { spawn } = require('node:child_process');

function requireRun(ok) {
  if (!ok) throw new Error('invalid run');
}

function isolatedTemp() {
  const { TASKFOOT_RUN_ID: id, LOCALAPPDATA: base, TEMP, TMP } = process.env;
  requireRun(process.platform === 'win32' && /^[0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12}$/.test(id));
  requireRun(/^[a-z]:\\/i.test(base) && path.normalize(base) === base);
  const home = path.join(base, 'TaskFoot', 'runs', id);
  const tmp = path.join(home, 'tmp');
  requireRun(TEMP === tmp && TMP === tmp);

  // Check parents before descending. Reject junctions and path aliases.
  let dir = path.parse(tmp).root;
  for (const name of tmp.slice(dir.length).split(path.sep)) {
    requireRun(!name.endsWith('.') && !name.endsWith(' ') && !name.includes(':'));
    dir = path.join(dir, name);
    requireRun(fs.lstatSync(dir).isDirectory());
  }
  requireRun(fs.realpathSync.native(tmp).toLowerCase() === tmp.toLowerCase());
  const start = path.join(home, 'started.json');
  const stat = fs.lstatSync(start);
  requireRun(stat.isFile() && stat.nlink === 1 && stat.size <= 65536);
  const record = JSON.parse(fs.readFileSync(start, 'utf8'));
  requireRun(record.schema_version === 1 && record.run_id === id);
  requireRun(!fs.existsSync(path.join(home, 'report.json')) && fs.readdirSync(tmp).length === 0);
  return tmp;
}

function synthetic(file, mib) {
  const fd = fs.openSync(file, 'wx');
  try {
    fs.ftruncateSync(fd, mib * 1024 * 1024);
  } finally {
    fs.closeSync(fd);
  }
}

try {
  const tmp = isolatedTemp();
  const deps = path.join(tmp, 'node_modules');
  fs.mkdirSync(deps);
  synthetic(path.join(deps, 'sample.bin'), 8);
  synthetic(path.join(tmp, 'demo.tar.gz'), 64);
  synthetic(path.join(tmp, 'other.bin'), 1);

  // No inherited pipes or background service. The child exits after 8 s.
  const child = spawn(process.execPath, ['-e', 'setTimeout(() => {}, 8000)'], {
    detached: true,
    stdio: 'ignore',
    windowsHide: true,
  });
  child.once('error', () => {
    console.error('未能启动演示子进程。');
    process.exitCode = 2;
  });
  child.unref();
} catch {
  console.error('无法安全创建样例，请通过 taskfoot run 在新的专用临时目录运行。');
  process.exitCode = 2;
}
