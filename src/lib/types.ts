/** `sbx ls --format json` の 1 要素。 */
export type Sandbox = {
  name: string;
  id: string;
  agent: string;
  status: string;
  /** 先頭が primary workspace。読み取り専用マウントは `/path:ro` の形。 */
  workspaces: string[];
  created_at: string | null;
  last_used_at: string | null;
  workspace_missing: boolean;
};

/** kits ディレクトリ配下で見つかったローカル kit。 */
export type Kit = {
  id: string;
  path: string;
  name: string | null;
  display_name: string | null;
  /** spec の schemaVersion（"2" や "3"）。 */
  schema_version: string | null;
  kind: string | null;
  requires_agent: string | null;
  /** kit ディレクトリの host-env が定義している環境変数のキー。 */
  host_env_keys: string[];
  /** 作成前に `sbx secret set` が要るもの。spec の credentials とサイドカーの #secret: の合併。 */
  required_secrets: string[];
  /** サイドカーの #mcp:。`sbx mcp add` 済みである必要があり、作成時に --static-mcp で渡す。 */
  required_mcp: string[];
  /** サイドカーの #file:。ホストに存在していてほしいファイル。 */
  required_files: string[];
  /** required_files のうち実際には無かったもの（Rust 側で判定済み）。 */
  missing_files: string[];
  /** secret を用意するコマンド（kit ディレクトリの secret-setup）。 */
  secret_setup: string | null;
  spec_file: string | null;
  error: string | null;
};

/** `sbx mcp ls` の 1 要素。 */
export type McpServer = {
  name: string;
  /** `ready` なら使える。`needs-auth` は登録済みだが認証がまだ。 */
  status: string;
  /** sbx が示す次の手順（例 `sbx mcp auth datadog`）。 */
  next_step: string | null;
};

/** 登録されていて、かつ使える状態か。 */
export function isMcpReady(servers: McpServer[], name: string): boolean {
  return servers.some((s) => s.name === name && s.status === 'ready');
}

/** まだ用意できていない前提条件。 */
export type Unmet = { secrets: string[]; mcp: string[]; files: string[] };

export function unmet(kit: Kit, secrets: string[], mcp: McpServer[]): Unmet {
  return {
    secrets: kit.required_secrets.filter((name) => !secrets.includes(name)),
    // 登録してあるだけでは足りない。OAuth 未認証だとゲートウェイが 403 を食う。
    mcp: kit.required_mcp.filter((name) => !isMcpReady(mcp, name)),
    // ファイルの有無はフロントから見られないので Rust の判定をそのまま使う。
    files: kit.missing_files
  };
}

export type WorkspaceMount = {
  path: string;
  readonly: boolean;
};

export type CreateRequest = {
  agent: string;
  name: string;
  /** 先頭が primary workspace。 */
  workspaces: WorkspaceMount[];
  /** `--kit` に渡す mixin 参照。 */
  kits: string[];
  /** `--static-mcp` に渡す、登録済み MCP サーバー名。 */
  static_mcp: string[];
};

/**
 * ターミナル連携先。`auto` は Herdr（GUI）のウィンドウ → herdr サーバー →
 * Ghostty の順に、使えるものを選ぶ。
 */
export type TerminalTarget = 'auto' | 'herdr' | 'herdr-gui' | 'ghostty' | 'custom';

export type AppSettings = {
  kits_dir: string;
  sbx_path: string;
  workspace_root: string;
  terminal: TerminalTarget;
  herdr_path: string;
  herdr_app_path: string;
  /** `terminal` が `custom` のときのテンプレート。`{command}` を置換する。 */
  terminal_command: string;
  focus_terminal: boolean;
};

export type TerminalInfo = {
  /** auto を解決した結果、実際に使われる連携先。 */
  effective: Exclude<TerminalTarget, 'auto'>;
  herdr_running: boolean;
  herdr_path: string | null;
  /** Herdr デスクトップアプリのウィンドウが開いているか。 */
  herdr_app_running: boolean;
  herdr_app_path: string | null;
  ghostty_installed: boolean;
};

export const TERMINAL_LABELS: Record<Exclude<TerminalTarget, 'auto'>, string> = {
  herdr: 'herdr',
  'herdr-gui': 'Herdr（GUI）',
  ghostty: 'Ghostty',
  custom: 'カスタムコマンド'
};

export type SbxInfo = {
  path: string;
  version: string;
};

export type LogLine = {
  stream: 'stdout' | 'stderr';
  text: string;
};

/** Rust 側の `LIFECYCLE_VERBS` に載っている動詞。 */
export type LifecycleVerb = 'rm' | 'stop' | 'prune';

/** kit の表示名。displayName → name → ディレクトリ名の順。 */
export function kitLabel(kit: Kit): string {
  return kit.display_name ?? kit.name ?? kit.id;
}

/** `--kit` に渡せるのは mixin だけ。kind 未記載のものは判断できないので許可する。 */
export function isMixin(kit: Kit): boolean {
  return kit.kind !== 'workload';
}

/**
 * v3 の kit か。v3 の mixin は v3 の workload としか組み合わせられず、
 * v1/v2 の kit とも混ぜられない（組み込みのエージェント名は v3 ではない）。
 */
export function isV3(kit: Kit): boolean {
  return kit.schema_version === '3';
}

/** v3 の mixin を載せる土台として既定で提案する workload。 */
export const V3_DEFAULT_WORKLOAD = 'docker.io/docker/sbx-kit-claude:latest';

/**
 * host-env の本文から、実際に効くキーを取り出す。
 * Rust 側の `parse_env` と同じ規則（空行と `#` 始まりを無視、最初の `=` で分割）。
 */
export function parseEnvKeys(text: string): string[] {
  return text
    .split('\n')
    .map((line) => line.trim())
    .filter((line) => line !== '' && !line.startsWith('#'))
    .map((line) => {
      // `=` を含まない行は変数ではないので捨てる。
      const at = line.indexOf('=');
      return at < 0 ? '' : line.slice(0, at).trim();
    })
    .filter((key) => key !== '');
}
