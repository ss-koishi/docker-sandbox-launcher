//! フロントエンドとやり取りするデータ構造。
//!
//! `sbx ls --format json` の出力をそのまま受けられる形にしてあるので、
//! CLI 側にフィールドが増えても既存フィールドの読み出しは壊れない。

use serde::{Deserialize, Serialize};

/// `sbx ls --format json` の 1 要素。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Sandbox {
    pub name: String,
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub agent: String,
    #[serde(default)]
    pub status: String,
    /// 先頭が primary workspace。読み取り専用マウントは `/path:ro` の形で入る。
    #[serde(default)]
    pub workspaces: Vec<String>,
    #[serde(default)]
    pub created_at: Option<String>,
    #[serde(default)]
    pub last_used_at: Option<String>,
    #[serde(default)]
    pub workspace_missing: bool,
}

/// kits ディレクトリ配下で見つかったローカル kit 1 件。
#[derive(Debug, Clone, Serialize)]
pub struct Kit {
    /// ディレクトリ名。ローカル kit ではこれが `--kit-arg` のハンドルになる。
    pub id: String,
    /// `--kit` にそのまま渡せる絶対パス。
    pub path: String,
    /// spec 内の `name`。
    pub name: Option<String>,
    /// spec 内の `displayName`。
    pub display_name: Option<String>,
    /// `mixin` など。`--kit` に渡せるのは mixin だけ。
    pub kind: Option<String>,
    /// この kit を使うときにホスト側の sbx へ渡す環境変数のキー。
    /// 値は表示しない（必要なら host-env ファイルを直接見る）。
    pub host_env_keys: Vec<String>,
    /// 作成前に `sbx secret set` が要るもの。
    /// descriptor の credential@N の `config.service` と、サイドカーの `#secret:` の合併。
    pub required_secrets: Vec<String>,
    /// サイドカーの `#mcp:`。登録済みの MCP サーバー名で、作成時に
    /// `--static-mcp` として渡す。
    pub required_mcp: Vec<String>,
    /// サイドカーの `#file:`。ホストに存在していてほしいファイル。
    /// Vertex が使うホストの ADC のように、sbx の外にある前提条件を表す。
    pub required_files: Vec<String>,
    /// `required_files` のうち、実際には無かったもの。
    pub missing_files: Vec<String>,
    /// descriptor の host-mount@N が宣言した sandbox 内のパス。
    pub host_mounts: Vec<KitHostMount>,
    /// secret を用意するためのコマンド（kit ディレクトリの secret-setup）。
    pub secret_setup: Option<String>,
    /// 見つかった descriptor の絶対パス。
    pub spec_file: Option<String>,
    /// 読み取りに失敗した、または v3 ではない場合の理由。あれば作成時に選べない。
    pub error: Option<String>,
}

/// kit の host-mount@N 1 件。
#[derive(Debug, Clone, Serialize)]
pub struct KitHostMount {
    /// sandbox 内のパス（descriptor の `config.path`）。
    pub path: String,
    /// サイドカーの `#mount:` で指定したホストのディレクトリ。
    /// 無ければ sbx が決めた場所（kit ごとの管理ディレクトリ）になる。
    pub host: Option<String>,
}

/// create 時に `--mount HOST:PATH` で渡す、host-mount@N のホスト側の差し替え。
/// sbx はこれを読み書き可能でしかマウントしない（`:ro` は拒否される）。
#[derive(Debug, Clone, Deserialize)]
pub struct HostMountArg {
    pub host: String,
    pub path: String,
}

impl HostMountArg {
    fn to_arg(&self) -> Result<String, String> {
        Ok(format!("{}:{}", absolute(&self.host)?, absolute(&self.path)?))
    }
}

/// `:` を含まない絶対パスか。`:` はマウント指定の区切り文字なので、黙って意味を変えないよう弾く。
fn absolute(path: &str) -> Result<&str, String> {
    let path = path.trim();
    if path.starts_with('/') && !path.contains(':') {
        Ok(path)
    } else {
        Err(format!("「:」を含まない絶対パスを指定してください: {path}"))
    }
}

/// create 時に渡す 1 つのホストディレクトリ。
#[derive(Debug, Clone, Deserialize)]
pub struct WorkspaceMount {
    pub path: String,
    #[serde(default)]
    pub readonly: bool,
    /// sandbox 内のマウント先。空ならホストと同じパスになる。
    /// 追加の workspace だけに付けられる（sbx v0.51 から）。
    #[serde(default)]
    pub target: Option<String>,
}

impl WorkspaceMount {
    /// `sbx create` の位置引数の形（`/path`、`/path:/target`、末尾に `:ro`）にする。
    pub fn to_arg(&self) -> Result<String, String> {
        let path = self.path.trim();
        if path.contains(':') {
            return Err(format!("パスに「:」は使えません: {path}"));
        }
        let mut arg = path.to_string();
        if let Some(target) = self.target.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
            arg = format!("{arg}:{}", absolute(target)?);
        }
        if self.readonly {
            arg.push_str(":ro");
        }
        Ok(arg)
    }
}

/// sandbox 作成リクエスト。
#[derive(Debug, Clone, Deserialize)]
pub struct CreateRequest {
    /// エージェント名、または kit 参照（`sbx create` の第 1 位置引数）。
    pub agent: String,
    pub name: String,
    /// 先頭が primary workspace。空なら bind mount なしで作られる。
    #[serde(default)]
    pub workspaces: Vec<WorkspaceMount>,
    /// `--kit` に渡す mixin 参照のリスト。
    #[serde(default)]
    pub kits: Vec<String>,
    /// `--static-mcp` に渡す、登録済み MCP サーバー名。
    #[serde(default)]
    pub static_mcp: Vec<String>,
    /// `--mount` に渡す、kit の host-mount のホスト側。
    #[serde(default)]
    pub mounts: Vec<HostMountArg>,
}

impl CreateRequest {
    /// `sbx` に渡す引数列を組み立てる。
    pub fn to_args(&self) -> Result<Vec<String>, String> {
        let agent = self.agent.trim();
        let name = self.name.trim();
        if name.is_empty() {
            return Err("sandbox 名を入力してください".into());
        }
        if agent.is_empty() {
            return Err("エージェント（または kit 参照）を選んでください".into());
        }

        let mut args = vec![
            "create".to_string(),
            agent.to_string(),
            "--name".to_string(),
            name.to_string(),
        ];
        for (i, mount) in self
            .workspaces
            .iter()
            .filter(|w| !w.path.trim().is_empty())
            .enumerate()
        {
            // sbx はマウント先を追加の workspace にしか認めない。
            if i == 0 && mount.target.as_deref().is_some_and(|t| !t.trim().is_empty()) {
                return Err("primary workspace にはマウント先を指定できません".into());
            }
            args.push(mount.to_arg()?);
        }
        for kit in self.kits.iter().filter(|k| !k.trim().is_empty()) {
            args.push("--kit".to_string());
            args.push(kit.trim().to_string());
        }
        for server in self.static_mcp.iter().filter(|s| !s.trim().is_empty()) {
            args.push("--static-mcp".to_string());
            args.push(server.trim().to_string());
        }
        for mount in &self.mounts {
            args.push("--mount".to_string());
            args.push(mount.to_arg()?);
        }
        Ok(args)
    }
}

/// アプリ自身の設定。`app_config_dir()/settings.json` に保存する。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    /// ローカル kit を置いてあるディレクトリ。
    pub kits_dir: String,
    /// sbx 実行ファイルのパス。空なら自動探索する。
    pub sbx_path: String,
    /// 「workspace を新規作成」したときの作成先。
    pub workspace_root: String,
    /// ターミナル連携先。`auto` | `herdr` | `herdr-gui` | `ghostty` | `custom`。
    pub terminal: String,
    /// herdr 実行ファイルのパス。空なら自動探索する。
    pub herdr_path: String,
    /// herdr-app（Herdr デスクトップアプリ）実行ファイルのパス。空なら自動探索する。
    pub herdr_app_path: String,
    /// `terminal` が `custom` のときのコマンドテンプレート。`{command}` を置換する。
    pub terminal_command: String,
    /// herdr で開いたあと、ターミナル側のアプリ（Ghostty / Herdr）を前面に出すか。
    pub focus_terminal: bool,
}

impl Default for AppSettings {
    fn default() -> Self {
        let home = home_dir();
        Self {
            kits_dir: join_home(&home, ".sbx/kits"),
            sbx_path: String::new(),
            workspace_root: join_home(&home, "sbx-workspaces"),
            terminal: "auto".into(),
            herdr_path: String::new(),
            herdr_app_path: String::new(),
            terminal_command: String::new(),
            focus_terminal: true,
        }
    }
}

/// `KEY=VALUE` を 1 行ずつ並べたテキストを解釈する。
/// 空行と `#` 始まりの行は読み飛ばし、キーが空のものは捨てる。
pub fn parse_env(text: &str) -> Vec<(String, String)> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .filter_map(|line| {
            let (key, value) = line.split_once('=')?;
            let key = key.trim();
            if key.is_empty() {
                return None;
            }
            Some((key.to_string(), value.trim().to_string()))
        })
        .collect()
}

/// 後から来たものが前を上書きするように環境変数を畳み込む。
pub fn merge_env(layers: &[Vec<(String, String)>]) -> Vec<(String, String)> {
    let mut merged: Vec<(String, String)> = Vec::new();
    for layer in layers {
        for (key, value) in layer {
            match merged.iter_mut().find(|(k, _)| k == key) {
                Some(slot) => slot.1 = value.clone(),
                None => merged.push((key.clone(), value.clone())),
            }
        }
    }
    merged
}

/// `sbx secret ls --format json` から secret 名を取り出す。
///
/// v0.50.0 は `{"secrets": [...], "custom_secrets": [...], ...}` を返すが、
/// 配列をそのまま返す版もありうる。形の変化で黙って空になると
/// 「ずっと未設定」に見えてしまうので、どちらも受けて迷ったらエラーにする。
///
/// sandbox 限定の secret は、これから作る sandbox には効かないので落とす。
pub fn parse_secret_names(value: &serde_json::Value) -> Result<Vec<String>, String> {
    let items = match value {
        serde_json::Value::Null => return Ok(Vec::new()),
        serde_json::Value::Array(items) => items.clone(),
        serde_json::Value::Object(map) => match map.get("secrets") {
            Some(serde_json::Value::Array(items)) => items.clone(),
            Some(serde_json::Value::Null) | None => Vec::new(),
            Some(other) => {
                return Err(format!(
                    "sbx secret ls の secrets が配列ではありません: {other}"
                ));
            }
        },
        other => return Err(format!("sbx secret ls の出力を解釈できません: {other}")),
    };

    Ok(items
        .iter()
        .filter(|item| match item["scope"].as_str() {
            None | Some("") | Some("global") => true,
            Some(_) => false,
        })
        .filter_map(|item| item["name"].as_str().map(str::to_string))
        .collect())
}

/// `sbx settings ls --json` の `kit.shortcuts.<agent>` キーから、選択できるエージェント名を得る。
/// ビルトインの一覧が CLI 側で増減しても追随する。
///
/// sbx v0.51 からビルトインの名前は `docker.io/sbx/<name>:latest`（v3）に解決されるので、
/// 値（差し替え先）は見ない。
pub fn parse_agents(value: &serde_json::Value) -> Result<Vec<String>, String> {
    let items = value
        .as_array()
        .ok_or_else(|| format!("sbx settings ls の出力を解釈できません: {value}"))?;
    let mut agents: Vec<String> = items
        .iter()
        .filter_map(|item| item["key"].as_str()?.strip_prefix("kit.shortcuts."))
        .map(str::to_string)
        .collect();
    agents.sort();
    agents.dedup();
    Ok(agents)
}

/// sbx に渡すエージェント名として受け付けるか。引数に使うので絞っておく。
pub fn validate_agent_name(agent: &str) -> Result<&str, String> {
    let ok = !agent.is_empty()
        && agent
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        && !agent.starts_with('-');
    if ok {
        Ok(agent)
    } else {
        Err(format!("エージェント名が不正です: {agent}"))
    }
}

/// binding を作るためだけに一時的に作る sandbox の名前。
pub fn binding_setup_sandbox(agent: &str) -> String {
    format!("sbx-launcher-{agent}-binding")
}

/// binding を作るために、ターミナルで対話的に実行するスクリプト。
///
/// binding（どの kit に secret を使わせるか）は `sbx create` が対話で確認するときにしか
/// 作れない（フラグが無い）。一時 sandbox を作って確認に答えてもらい、すぐ消す。
/// 引数は `$1`=sbx のパス、`$2`=一時 sandbox 名、`$3`=エージェント名で渡し、
/// スクリプト本体に値を埋め込まない。AppleScript 経由でも崩れないよう 1 行にする。
pub const BINDING_SETUP_SCRIPT: &str = concat!(
    r#"sbx="$1"; name="$2"; agent="$3"; "#,
    r#"echo "${agent} が使う認証情報の binding を作成します。"; "#,
    r#"echo "確認が出たら許可してください。一時 sandbox「${name}」は最後に削除します。"; echo; "#,
    r#""$sbx" rm --force "$name" >/dev/null 2>&1; "#,
    r#""$sbx" create "$agent" --name "$name"; status=$?; "#,
    r#""$sbx" rm --force "$name" >/dev/null 2>&1; echo; "#,
    r#"if [ "$status" -eq 0 ]; then echo "完了しました。アプリに戻ってください。"; "#,
    r#"else echo "sbx create が失敗しました（終了コード ${status}）。"; fi; "#,
    r#"printf "Enter で閉じます"; read _ || true"#,
);

/// `sbx mcp ls` の 1 要素。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpServer {
    pub name: String,
    /// `ready` なら使える。`needs-auth` は登録済みだが認証がまだ。
    #[serde(default)]
    pub status: String,
    /// sbx が示す次の手順（例 `sbx mcp auth datadog`）。
    #[serde(default)]
    pub next_step: Option<String>,
}

/// sbx の検出結果。設定画面で「見つかっているか」を示すのに使う。
#[derive(Debug, Clone, Serialize)]
pub struct SbxInfo {
    pub path: String,
    pub version: String,
}

pub fn home_dir() -> String {
    std::env::var("HOME").unwrap_or_default()
}

fn join_home(home: &str, rel: &str) -> String {
    if home.is_empty() {
        String::new()
    } else {
        format!("{home}/{rel}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mount(path: &str, readonly: bool) -> WorkspaceMount {
        WorkspaceMount {
            path: path.into(),
            readonly,
            target: None,
        }
    }

    fn mount_at(path: &str, target: &str, readonly: bool) -> WorkspaceMount {
        WorkspaceMount {
            target: Some(target.into()),
            ..mount(path, readonly)
        }
    }

    fn request() -> CreateRequest {
        CreateRequest {
            agent: "claude-vertex".into(),
            name: "my-project".into(),
            workspaces: vec![
                mount("/Users/me/sbx-workspaces/my-project", false),
                mount("/Users/me/src/acme", true),
            ],
            kits: vec!["/Users/me/.sbx/kits/aws".into()],
            static_mcp: vec!["datadog".into()],
            mounts: Vec::new(),
        }
    }

    #[test]
    fn primary_が先頭で_ro_は接尾辞になる() {
        assert_eq!(
            request().to_args().unwrap(),
            vec![
                "create",
                "claude-vertex",
                "--name",
                "my-project",
                "/Users/me/sbx-workspaces/my-project",
                "/Users/me/src/acme:ro",
                "--kit",
                "/Users/me/.sbx/kits/aws",
                "--static-mcp",
                "datadog",
            ]
        );
    }

    #[test]
    fn 追加の_workspace_にマウント先を付けられる() {
        let req = CreateRequest {
            workspaces: vec![
                mount("/Users/me/ws", false),
                mount_at("/Users/me/data", "/home/agent/data", true),
                mount_at("/Users/me/other", "  ", false),
            ],
            ..request()
        };

        let args = req.to_args().unwrap();
        assert!(args.contains(&"/Users/me/data:/home/agent/data:ro".into()));
        // 空白だけのマウント先は指定なし扱い。
        assert!(args.contains(&"/Users/me/other".into()));
    }

    #[test]
    fn マウント先とパスの不正を弾く() {
        let with = |workspaces| CreateRequest {
            workspaces,
            ..request()
        };
        // primary にはマウント先を付けられない。
        assert!(with(vec![mount_at("/ws", "/x", false)]).to_args().is_err());
        // 相対パス、区切り文字入り。
        assert!(with(vec![mount("/ws", false), mount_at("/a", "rel", false)]).to_args().is_err());
        assert!(with(vec![mount("/ws", false), mount_at("/a", "/x:y", false)]).to_args().is_err());
        assert!(with(vec![mount("/ws", false), mount("/a:b", false)]).to_args().is_err());
    }

    #[test]
    fn kit_の_host_mount_を_mount_で渡す() {
        let hub = |host: &str, path: &str| HostMountArg {
            host: host.into(),
            path: path.into(),
        };
        let req = CreateRequest {
            mounts: vec![hub("/Users/me/.local/state/sbx-aws-hub", "/home/agent/.sbx-aws")],
            ..request()
        };
        let args = req.to_args().unwrap();
        assert_eq!(
            args[args.len() - 2..],
            ["--mount", "/Users/me/.local/state/sbx-aws-hub:/home/agent/.sbx-aws"]
        );

        for bad in [hub("rel", "/x"), hub("/a", "x"), hub("/a:b", "/x"), hub("/a", "/x:ro")] {
            let req = CreateRequest {
                mounts: vec![bad],
                ..request()
            };
            assert!(req.to_args().is_err());
        }
    }

    #[test]
    fn 空の_workspace_と_kit_は落とす() {
        let req = CreateRequest {
            workspaces: vec![mount("  ", false)],
            kits: vec!["".into(), "  ".into()],
            static_mcp: vec!["".into()],
            ..request()
        };

        assert_eq!(
            req.to_args().unwrap(),
            vec!["create", "claude-vertex", "--name", "my-project"]
        );
    }

    fn pair(key: &str, value: &str) -> (String, String) {
        (key.to_string(), value.to_string())
    }

    #[test]
    fn 環境変数の複数行テキストを解釈する() {
        let text = "
            # コメントは無視する
            ANTHROPIC_VERTEX_PROJECT_ID=my-gcp-project
            CLOUD_ML_REGION = global

            EMPTY=
            =値だけ
            値なし
        ";

        assert_eq!(
            parse_env(text),
            vec![
                pair("ANTHROPIC_VERTEX_PROJECT_ID", "my-gcp-project"),
                pair("CLOUD_ML_REGION", "global"),
                pair("EMPTY", ""),
            ]
        );
    }

    #[test]
    fn 値に等号が含まれていても壊れない() {
        assert_eq!(
            parse_env("OTEL_RESOURCE_ATTRIBUTES=team.member=foo@example.com"),
            vec![pair("OTEL_RESOURCE_ATTRIBUTES", "team.member=foo@example.com")]
        );
    }

    #[test]
    fn 環境変数は後のレイヤーが勝つ() {
        let first = parse_env("A=1\nB=2");
        let second = parse_env("B=99\nC=3");

        assert_eq!(
            merge_env(&[first, second]),
            vec![pair("A", "1"), pair("B", "99"), pair("C", "3")]
        );
    }

    #[test]
    fn sbx_settings_ls_から_エージェント名を読む() {
        let value = serde_json::json!([
            {"key": "browser.enabled", "value": true},
            {"key": "kit.shortcuts.codex", "value": ""},
            {"key": "kit.shortcuts.claude", "value": "docker.io/sbx/claude:latest", "source": "override"},
            {"key": "kit.shortcuts.shell", "value": "  "},
        ]);
        assert_eq!(parse_agents(&value).unwrap(), vec!["claude", "codex", "shell"]);
    }

    #[test]
    fn エージェント名を検証する() {
        assert!(validate_agent_name("claude").is_ok());
        assert!(validate_agent_name("claude-vertex").is_ok());
        for bad in ["", "-x", "Claude", "a b", "a.b", "a;b"] {
            assert!(validate_agent_name(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn binding_用スクリプトは_1_行で値を埋め込まない() {
        assert!(!BINDING_SETUP_SCRIPT.contains('\n'));
        assert!(!BINDING_SETUP_SCRIPT.contains("claude"));
    }

    #[test]
    fn sbx_settings_ls_が配列でなければエラーにする() {
        assert!(parse_agents(&serde_json::json!({"settings": []})).is_err());
    }

    /// `sbx secret ls --format json`（v0.50.0）の実出力。配列ではなくオブジェクト。
    /// ここを配列だと思い込んでいたために secret が常に未設定扱いになっていた。
    #[test]
    fn sbx_secret_ls_の_json_を読める() {
        let json = serde_json::json!({
            "secrets": [
                {"scope": "global", "type": "service", "name": "datadog-pat", "secret": "(stored)"},
                {"scope": "global", "type": "service", "name": "gcp", "secret": "(stored)"},
                {"scope": "my-sandbox", "type": "service", "name": "scoped", "secret": "(stored)"}
            ],
            "custom_secrets": [],
            "shadowed_services": [],
            "env_only_count": 0
        });

        // sandbox 限定のものは、これから作る sandbox には効かないので落とす。
        assert_eq!(
            parse_secret_names(&json).unwrap(),
            vec!["datadog-pat", "gcp"]
        );
    }

    #[test]
    fn secret_の_json_が配列でも空でも読める() {
        let bare = serde_json::json!([{"name": "gcp"}]);
        assert_eq!(parse_secret_names(&bare).unwrap(), vec!["gcp"]);

        assert!(parse_secret_names(&serde_json::json!(null)).unwrap().is_empty());
        assert!(parse_secret_names(&serde_json::json!([])).unwrap().is_empty());
        assert!(parse_secret_names(&serde_json::json!({})).unwrap().is_empty());
    }

    #[test]
    fn secret_の_json_が想定外ならエラーにする() {
        // 黙って空を返すと「ずっと未設定」に見えてしまうので、気づけるようにする。
        assert!(parse_secret_names(&serde_json::json!({"secrets": "oops"})).is_err());
        assert!(parse_secret_names(&serde_json::json!("oops")).is_err());
    }

    /// `sbx ls --format json`（v0.50.0）の実出力をそのまま読めることを固定しておく。
    #[test]
    fn sbx_ls_の_json_を読める() {
        let json = r#"[
          {
            "name": "aws-ro",
            "id": "59409586-1d7c-4ced-9aed-b27b55409a5e",
            "agent": "claude-vertex",
            "status": "running",
            "last_used_at": "2026-10-29T01:44:45.856038Z",
            "workspaces": [
              "/Users/me/sbx-workspaces/aws-ro",
              "/Users/me/src/acme:ro"
            ],
            "created_at": "2026-10-20T04:59:55Z"
          },
          {
            "name": "gcp-co2",
            "id": "1917c3c3-8dd1-4aeb-9721-3da525a2d0f7",
            "agent": "claude",
            "status": "stopped",
            "workspaces": ["/Users/me/.config/sbx-kits/claude-code"],
            "created_at": "2026-10-19T04:53:17Z",
            "workspace_missing": true
          }
        ]"#;

        let list: Vec<Sandbox> = serde_json::from_str(json).unwrap();

        assert_eq!(list.len(), 2);
        assert_eq!(list[0].workspaces[1], "/Users/me/src/acme:ro");
        assert!(!list[0].workspace_missing);
        // last_used_at が無い要素もある。
        assert_eq!(list[1].last_used_at, None);
        assert!(list[1].workspace_missing);
    }

    #[test]
    fn 名前とエージェントは必須() {
        let no_name = CreateRequest {
            name: "  ".into(),
            ..request()
        };
        let no_agent = CreateRequest {
            agent: "".into(),
            ..request()
        };

        assert!(no_name.to_args().is_err());
        assert!(no_agent.to_args().is_err());
    }
}
