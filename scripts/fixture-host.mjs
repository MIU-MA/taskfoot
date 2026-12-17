// Only used by tests. A new Codex home can try to fetch bundled plugins.
// Turn that off and restrict both Git and HTTP clients to local fixtures.
// Never forward the caller's credentials, Codex home or proxy settings.
export const stdio = ['app-server', '--stdio', '--disable', 'plugins', '--disable', 'remote_plugin']
export function fixtureEnv(home, profile, base) {
  const env = {
    CODEX_HOME: home, USERPROFILE: home, LOCALAPPDATA: profile, APPDATA: profile,
    TEMP: base, TMP: base, USERNAME: 'taskfoot_fixture',
    GIT_CONFIG_NOSYSTEM: '1', GIT_CONFIG_GLOBAL: 'NUL', GIT_CEILING_DIRECTORIES: base,
    GIT_ALLOW_PROTOCOL: 'file', GIT_TERMINAL_PROMPT: '0',
    GIT_CONFIG_COUNT: '1', GIT_CONFIG_KEY_0: 'protocol.allow', GIT_CONFIG_VALUE_0: 'never',
    HTTPS_PROXY: 'http://127.0.0.1:1', HTTP_PROXY: 'http://127.0.0.1:1',
    ALL_PROXY: 'http://127.0.0.1:1', NO_PROXY: 'localhost,127.0.0.1'
  }
  for (const key of ['SystemRoot', 'SystemDrive', 'ProgramFiles', 'PATH', 'PATHEXT', 'ComSpec', 'windir']) {
    env[key] = process.env[key]
  }
  return env
}
