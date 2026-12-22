//! kits ディレクトリの走査。
//!
//! 「kit = v3 の descriptor を 1 つ持つサブディレクトリ」として扱う。descriptor は
//! `<ディレクトリ名>.yaml` が基本で、sbx v0.51 からは `spec.yaml` も v3 として読まれる。
//! 中身は構造体に落とさず、必要なキーだけ拾う。
//!
//! v1/v2 の kit は sbx v0.57 で非推奨になり、v3 とも組み合わせられないので扱わない。
//! `spec.yml` などで見つかった v1/v2 は、選べないよう error を付けて一覧に出す
//! （黙って消すと「なぜ出てこないのか」が分からないため）。

use std::path::Path;

use crate::model::{Kit, KitHostMount};

/// このアプリが扱う kit のスキーマ。
const SCHEMA_VERSION: &str = "3";

/// v3 の capability で、sbx secret を要求するもの。
const CREDENTIAL_CAPABILITY: &str = "com.docker.sandbox/credential@";

/// v3 の capability で、sandbox 内のパスにホストのディレクトリを共有するもの。
/// kit が決められるのは sandbox 内のパスだけで、ホスト側は sbx が決めるか、
/// 作成時の `--mount HOST:PATH` で差し替える。
const HOST_MOUNT_CAPABILITY: &str = "com.docker.sandbox/host-mount@";

/// kit ディレクトリに置く、ホスト側 sbx へ渡す環境変数のファイル。
///
/// descriptor には書けない（未知のキーは `sbx kit validate` が弾く）ので、
/// このアプリ独自のサイドカーとして扱う。sbx はこのファイルを見ない。
pub const HOST_ENV_FILE: &str = "host-env";

/// kit を使う前にホストで済ませておく手順を書いておくファイル。
///
/// `sbx secret set` の引数は環境ごとに違い（どのサービスアカウントを
/// impersonate するか等）、MCP サーバーの登録は descriptor に書く口が無い。host-env と同じく
/// このアプリ独自のサイドカーとして扱う。sbx はこのファイルを見ない。
///
/// 先頭にディレクティブを書くと、アプリが用意済みかを確認する。
/// ディレクティブはコメント形式なので、ファイルごとシェルに貼っても動く。
///
/// ```sh
/// #secret: mcp:datadog:pat   → sbx secret ls と突き合わせる
/// #mcp: datadog              → sbx mcp ls と突き合わせ、作成時に --static-mcp で渡す
/// #file: ~/.config/...       → ホストにそのファイルがあるかを見る
/// #mount: ~/dir:/home/agent/x → host-mount@1 のパスに、作成時の --mount でこのディレクトリを渡す
/// ```
pub const SECRET_SETUP_FILE: &str = "secret-setup";

const SECRET_DIRECTIVE: &str = "#secret:";
const MCP_DIRECTIVE: &str = "#mcp:";
const FILE_DIRECTIVE: &str = "#file:";
const MOUNT_DIRECTIVE: &str = "#mount:";

/// サイドカーを読み取った結果。
#[derive(Default)]
struct Setup {
    secrets: Vec<String>,
    mcp: Vec<String>,
    files: Vec<String>,
    /// `#mount:` の (sandbox 内のパス, ホストのディレクトリ)。
    mounts: Vec<(String, String)>,
    /// ディレクティブを除いた、画面に出すコマンド。
    command: String,
}

/// サイドカーを、ディレクティブと「表示するコマンド」に分ける。
fn parse_setup(text: &str) -> Setup {
    let mut setup = Setup::default();
    let mut lines = Vec::new();

    for line in text.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix(SECRET_DIRECTIVE) {
            push_name(&mut setup.secrets, rest);
        } else if let Some(rest) = trimmed.strip_prefix(MCP_DIRECTIVE) {
            push_name(&mut setup.mcp, rest);
        } else if let Some(rest) = trimmed.strip_prefix(FILE_DIRECTIVE) {
            push_name(&mut setup.files, &expand_home(rest.trim()));
        } else if let Some(rest) = trimmed.strip_prefix(MOUNT_DIRECTIVE) {
            // HOST:PATH。ホスト側に `:` は来ない前提（sbx の --mount と同じ）。
            if let Some((host, path)) = rest.trim().split_once(':') {
                let (host, path) = (expand_home(host.trim()), path.trim().to_string());
                if !host.is_empty() && !path.is_empty() && !setup.mounts.iter().any(|(p, _)| *p == path) {
                    setup.mounts.push((path, host));
                }
            }
        } else {
            lines.push(line);
        }
    }

    setup.command = lines.join("\n").trim().to_string();
    setup
}

/// 先頭の `~` をホームに展開する。それ以外はそのまま。
fn expand_home(path: &str) -> String {
    match path.strip_prefix("~/") {
        Some(rest) => format!("{}/{rest}", crate::model::home_dir()),
        None => path.to_string(),
    }
}

fn push_name(into: &mut Vec<String>, raw: &str) {
    let name = raw.trim();
    if !name.is_empty() && !into.iter().any(|n| n == name) {
        into.push(name.to_string());
    }
}

/// 1 つの kit ディレクトリの host-env を読む。無ければ空。
pub fn host_env(kit_dir: &str) -> Vec<(String, String)> {
    std::fs::read_to_string(Path::new(kit_dir).join(HOST_ENV_FILE))
        .map(|text| crate::model::parse_env(&text))
        .unwrap_or_default()
}

/// 複数の kit の host-env を、並び順どおりに後勝ちで畳み込む。
pub fn host_env_for(kit_dirs: &[String]) -> Vec<(String, String)> {
    let layers: Vec<_> = kit_dirs.iter().map(|d| host_env(d)).collect();
    crate::model::merge_env(&layers)
}

/// `path` が kits ディレクトリ配下かを確かめ、そのパスを返す。
///
/// リンクを辿る前のパスで判定する。kit をリポジトリから
/// `~/.sbx/kits/<name>` へシンボリックリンクして置く使い方があり、
/// 辿ってから比べるとそれらが「外」になってしまうため。
/// 代わりに `..` を含むパスと相対パスは受け付けない。
pub fn inside(kits_dir: &str, path: &str) -> Result<std::path::PathBuf, String> {
    use std::path::Component;

    let outside = || Err("kits ディレクトリの外は操作できません".to_string());
    let target = Path::new(path);
    if !target.is_absolute() || target.components().any(|c| c == Component::ParentDir) {
        return outside();
    }

    let root = Path::new(kits_dir.trim());
    // 設定値と、それを解決したパスのどちらの下でもよい（/tmp → /private/tmp など）。
    let resolved = std::fs::canonicalize(root)
        .map_err(|e| format!("kits ディレクトリを解決できませんでした: {e}"))?;
    let is_inside = |base: &Path| target.starts_with(base) && target != base;
    if !(is_inside(root) || is_inside(&resolved)) {
        return outside();
    }
    if !target.exists() {
        return Err(format!("{path} が見つかりません"));
    }
    Ok(target.to_path_buf())
}

/// `dir` 直下のサブディレクトリを kit として列挙する。表示名順に並べて返す。
pub fn scan(dir: &str) -> Result<Vec<Kit>, String> {
    let dir = dir.trim();
    if dir.is_empty() {
        return Err("kits ディレクトリが設定されていません".into());
    }
    let root = Path::new(dir);
    if !root.is_dir() {
        return Err(format!("kits ディレクトリが見つかりません: {dir}"));
    }

    let entries =
        std::fs::read_dir(root).map_err(|e| format!("{dir} を読み取れませんでした: {e}"))?;

    let mut kits: Vec<Kit> = entries
        .filter_map(Result::ok)
        .filter(|e| e.path().is_dir())
        .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
        .filter_map(|e| read_kit(&e.path()))
        .collect();

    kits.sort_by(|a, b| a.label().to_lowercase().cmp(&b.label().to_lowercase()));
    Ok(kits)
}

/// kit ディレクトリの descriptor を探す。`<ディレクトリ名>.yaml` を優先し、
/// 無ければ `spec.yaml` を見る。`spec.yml` も探すのは、残っている v1/v2 の kit を
/// 「v3 ではない」と知らせるため。
fn find_spec_file(path: &Path, id: &str) -> Option<std::path::PathBuf> {
    [
        format!("{id}.yaml"),
        format!("{id}.yml"),
        "spec.yaml".to_string(),
        "spec.yml".to_string(),
    ]
    .iter()
    .map(|name| path.join(name))
    .find(|p| p.is_file())
}

/// spec ファイルを持たないディレクトリは kit ではないので `None` を返す。
fn read_kit(path: &Path) -> Option<Kit> {
    let id = path.file_name()?.to_string_lossy().to_string();
    let spec_file = find_spec_file(path, &id)?;

    let dir = path.display().to_string();
    let setup = std::fs::read_to_string(path.join(SECRET_SETUP_FILE))
        .map(|text| parse_setup(&text))
        .unwrap_or_default();

    // ファイルの有無はここで見る。フロントからは stat できないため。
    let missing_files = setup
        .files
        .iter()
        .filter(|p| !Path::new(p).exists())
        .cloned()
        .collect();

    let mut kit = Kit {
        id,
        host_env_keys: host_env(&dir).into_iter().map(|(k, _)| k).collect(),
        path: dir,
        name: None,
        display_name: None,
        kind: None,
        // descriptor の credential は下で足す。ここはサイドカー由来の分。
        required_secrets: setup.secrets,
        required_mcp: setup.mcp,
        required_files: setup.files,
        missing_files,
        host_mounts: Vec::new(),
        secret_setup: Some(setup.command).filter(|c| !c.is_empty()),
        spec_file: Some(spec_file.display().to_string()),
        error: None,
    };

    match std::fs::read_to_string(&spec_file)
        .map_err(|e| e.to_string())
        .and_then(|text| serde_yaml::from_str::<serde_yaml::Value>(&text).map_err(|e| e.to_string()))
    {
        Ok(spec) => {
            kit.name = string_at(&spec, &["name"]);
            kit.display_name = string_at(&spec, &["displayName"]);
            kit.kind = string_at(&spec, &["kind"]);
            for service in capability_configs(&spec, CREDENTIAL_CAPABILITY, "service") {
                push_name(&mut kit.required_secrets, &service);
            }
            // ホスト側を差し替えられるのは、kit が宣言したパスだけ。
            for path in capability_configs(&spec, HOST_MOUNT_CAPABILITY, "path") {
                if kit.host_mounts.iter().any(|m| m.path == path) {
                    continue;
                }
                let host = setup.mounts.iter().find(|(p, _)| *p == path).map(|(_, h)| h.clone());
                kit.host_mounts.push(KitHostMount { path, host });
            }
            // `schemaVersion: 2` と引用符なしで書かれることもある。
            let schema = scalar_at(&spec, &["schemaVersion"]);
            if schema.as_deref() != Some(SCHEMA_VERSION) {
                kit.error = Some(format!(
                    "v3 の kit ではありません（schemaVersion: {}）。v1/v2 は sbx で非推奨のため使えません",
                    schema.as_deref().unwrap_or("なし")
                ));
            }
        }
        Err(e) => kit.error = Some(format!("spec を読めませんでした: {e}")),
    }

    Some(kit)
}

/// `capabilities` から、`type` が `prefix` で始まるものの `config.<key>` を集める。
///
/// ```yaml
/// capabilities:
///   - type: com.docker.sandbox/credential@1
///     config: {service: github}        # ← (credential@, "service") で "github"
///   - group:                           # グループの中も見る
///       capabilities: [...]
/// ```
fn capability_configs(spec: &serde_yaml::Value, prefix: &str, key: &str) -> Vec<String> {
    fn walk(items: &serde_yaml::Value, prefix: &str, key: &str, found: &mut Vec<String>) {
        let Some(items) = items.as_sequence() else {
            return;
        };
        for item in items {
            let matches = string_at(item, &["type"]).is_some_and(|t| t.starts_with(prefix));
            if matches {
                if let Some(value) = string_at(item, &["config", key]) {
                    found.push(value);
                }
            }
            if let Some(group) = item
                .as_mapping()
                .and_then(|m| m.get(serde_yaml::Value::from("group")))
                .and_then(|g| g.as_mapping())
                .and_then(|g| g.get(serde_yaml::Value::from("capabilities")))
            {
                walk(group, prefix, key, found);
            }
        }
    }

    let mut found = Vec::new();
    if let Some(items) = spec
        .as_mapping()
        .and_then(|m| m.get(serde_yaml::Value::from("capabilities")))
    {
        walk(items, prefix, key, &mut found);
    }
    found
}

/// [`string_at`] と同じだが、数値や真偽値も文字列にして返す。
fn scalar_at(value: &serde_yaml::Value, path: &[&str]) -> Option<String> {
    let mut current = value;
    for key in path {
        current = current.as_mapping()?.get(serde_yaml::Value::from(*key))?;
    }
    match current {
        serde_yaml::Value::String(s) => Some(s.clone()),
        serde_yaml::Value::Number(n) => Some(n.to_string()),
        serde_yaml::Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

/// ネストしたマッピングを辿って文字列を取り出す。形が違えば素直に `None`。
fn string_at(value: &serde_yaml::Value, path: &[&str]) -> Option<String> {
    let mut current = value;
    for key in path {
        current = current.as_mapping()?.get(serde_yaml::Value::from(*key))?;
    }
    current.as_str().map(|s| s.to_string())
}

impl Kit {
    /// 一覧に出す名前。displayName → name → ディレクトリ名の順に使う。
    pub fn label(&self) -> &str {
        self.display_name
            .as_deref()
            .or(self.name.as_deref())
            .unwrap_or(&self.id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// テスト用の使い捨てディレクトリ。drop で消す。
    struct TempDir(std::path::PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "dsl-test-{tag}-{}-{:?}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        /// `<name>/<name>.yaml` に descriptor を置く。`schemaVersion` が無ければ v3 にする。
        /// `None` なら descriptor の無いただのディレクトリを作る。
        fn kit(&self, name: &str, descriptor: Option<&str>) {
            self.kit_file(name, &format!("{name}.yaml"), descriptor);
        }

        fn kit_file(&self, name: &str, file: &str, descriptor: Option<&str>) {
            let dir = self.0.join(name);
            std::fs::create_dir_all(&dir).unwrap();
            if let Some(text) = descriptor {
                let text = if text.contains("schemaVersion") {
                    text.to_string()
                } else {
                    format!("schemaVersion: \"3\"\n{text}")
                };
                std::fs::write(dir.join(file), text).unwrap();
            }
        }

        fn with_host_env(&self, name: &str, text: &str) {
            std::fs::write(self.0.join(name).join(HOST_ENV_FILE), text).unwrap();
        }

        fn dir(&self, name: &str) -> String {
            self.0.join(name).display().to_string()
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn descriptor_のあるディレクトリだけを_kit_として返す() {
        let tmp = TempDir::new("scan");
        tmp.kit("aws", Some("kind: mixin\ndisplayName: AWS CLI\n"));
        // descriptor を持たないので kit ではない。
        tmp.kit("files", None);
        // ドット始まりは無視する。
        tmp.kit(".hidden", Some("kind: mixin\n"));
        // stem がディレクトリ名と違う yaml は descriptor ではない。
        tmp.kit_file("other", "something.yaml", Some("kind: mixin\n"));

        let kits = scan(&tmp.0.display().to_string()).unwrap();

        assert_eq!(kits.len(), 1);
        assert_eq!(kits[0].id, "aws");
        assert_eq!(kits[0].kind.as_deref(), Some("mixin"));
        assert_eq!(kits[0].label(), "AWS CLI");
        assert!(kits[0]
            .spec_file
            .as_deref()
            .unwrap()
            .ends_with("aws/aws.yaml"));
        assert!(kits[0].error.is_none());
    }

    #[test]
    fn spec_yaml_も_v3_の_descriptor_として読む() {
        let tmp = TempDir::new("spec-yaml");
        tmp.kit_file("a", "spec.yaml", Some("kind: mixin\n"));
        // 両方あれば <ディレクトリ名>.yaml を使う。
        tmp.kit_file("b", "spec.yaml", Some("kind: mixin\ndisplayName: spec\n"));
        tmp.kit("b", Some("kind: mixin\ndisplayName: named\n"));

        let kits = scan(&tmp.0.display().to_string()).unwrap();
        let by_id = |id: &str| kits.iter().find(|k| k.id == id).unwrap().clone();

        assert!(by_id("a").error.is_none());
        assert_eq!(by_id("b").label(), "named");
    }

    #[test]
    fn v3_でない_kit_は_error_を付けて返す() {
        let tmp = TempDir::new("legacy");
        tmp.kit_file("v2", "spec.yml", Some("schemaVersion: 2\nkind: mixin\nname: v2\n"));
        tmp.kit_file("none", "spec.yaml", Some("schemaVersion: \"\"\nkind: mixin\n"));

        let kits = scan(&tmp.0.display().to_string()).unwrap();
        let by_id = |id: &str| kits.iter().find(|k| k.id == id).unwrap().clone();

        // 引用符なしの数値でも読み、理由に含める。
        assert!(by_id("v2").error.unwrap().contains("schemaVersion: 2"));
        assert!(by_id("none").error.is_some());
        // 名前は読めるので一覧には出せる。
        assert_eq!(by_id("v2").label(), "v2");
    }

    #[test]
    fn 壊れた_descriptor_は_error_を付けて返す() {
        let tmp = TempDir::new("broken");
        tmp.kit("bad", Some("kind: mixin\n  name: [unbalanced\n"));

        let kits = scan(&tmp.0.display().to_string()).unwrap();

        assert_eq!(kits.len(), 1);
        assert!(kits[0].error.is_some());
        // 名前が読めなくてもディレクトリ名で表示できる。
        assert_eq!(kits[0].label(), "bad");
    }

    #[test]
    fn host_env_を読んで一覧にキーを出す() {
        let tmp = TempDir::new("hostenv");
        tmp.kit("vertex", Some("kind: mixin\n"));
        tmp.with_host_env(
            "vertex",
            "# claude-vertex がホスト側で要求する\nANTHROPIC_VERTEX_PROJECT_ID=p1\nCLOUD_ML_REGION=global\n",
        );
        // host-env を持たない kit は空のまま。
        tmp.kit("plain", Some("kind: mixin\n"));

        let kits = scan(&tmp.0.display().to_string()).unwrap();
        let by_id = |id: &str| kits.iter().find(|k| k.id == id).unwrap().clone();

        assert_eq!(
            by_id("vertex").host_env_keys,
            vec!["ANTHROPIC_VERTEX_PROJECT_ID", "CLOUD_ML_REGION"]
        );
        assert!(by_id("plain").host_env_keys.is_empty());
    }

    #[test]
    fn 複数の_kit_の_host_env_を畳み込む() {
        let tmp = TempDir::new("merge");
        tmp.kit("a", Some("kind: mixin\n"));
        tmp.kit("b", Some("kind: mixin\n"));
        tmp.with_host_env("a", "SHARED=from-a\nONLY_A=1\n");
        tmp.with_host_env("b", "SHARED=from-b\n");

        // 後ろの kit が勝つ。
        assert_eq!(
            host_env_for(&[tmp.dir("a"), tmp.dir("b")]),
            vec![
                ("SHARED".to_string(), "from-b".to_string()),
                ("ONLY_A".to_string(), "1".to_string()),
            ]
        );
        // 存在しないディレクトリを混ぜても落ちない。
        assert!(host_env_for(&["/no/such/kit".to_string()]).is_empty());
    }

    #[test]
    fn credential_capability_から必要な_secret_を拾う() {
        let tmp = TempDir::new("secrets");
        tmp.kit(
            "aws-readonly",
            Some(
                "displayName: AWS read-only\nkind: mixin\nrequires: [\"node >= 20\"]\ncapabilities:\n  \
                 - type: com.docker.sandbox/network-policy@1\n    config: {runtime: {allow: [\"**.amazonaws.com:443\"]}}\n  \
                 - type: com.docker.sandbox/credential@1\n    config: {service: github, phase: runtime}\n  \
                 - group:\n      capabilities:\n        \
                 - type: com.docker.sandbox/credential@1\n          config: {service: gcp}\n",
            ),
        );
        // credential を持たない kit は空のまま。
        tmp.kit("plain", Some("kind: mixin\n"));
        std::fs::write(
            tmp.0.join("aws-readonly").join(SECRET_SETUP_FILE),
            "sbx secret set gcp --command \"...\" --refresh 45m\n",
        )
        .unwrap();

        let kits = scan(&tmp.0.display().to_string()).unwrap();
        let by_id = |id: &str| kits.iter().find(|k| k.id == id).unwrap().clone();

        let kit = by_id("aws-readonly");
        assert_eq!(kit.required_secrets, vec!["github", "gcp"]);
        assert!(kit.secret_setup.unwrap().contains("--refresh 45m"));
        assert!(by_id("plain").required_secrets.is_empty());
        assert_eq!(by_id("plain").secret_setup, None);
    }

    #[test]
    fn host_mount_のパスに_mount_ディレクティブのホストを対応づける() {
        let tmp = TempDir::new("host-mount");
        tmp.kit(
            "aws-readonly",
            Some(
                "kind: mixin\ncapabilities:\n  \
                 - type: com.docker.sandbox/host-mount@1\n    config: {path: /home/agent/.sbx-aws, mode: \"0700\"}\n  \
                 - group:\n      capabilities:\n        \
                 - type: com.docker.sandbox/host-mount@1\n          config: {path: /home/agent/.cache}\n",
            ),
        );
        std::fs::write(
            tmp.0.join("aws-readonly").join(SECRET_SETUP_FILE),
            "#mount: ~/.local/state/sbx-aws-hub:/home/agent/.sbx-aws\n\
             #mount: /elsewhere:/home/agent/undeclared\n\
             sbx-aws-hub-refresh\n",
        )
        .unwrap();

        let kits = scan(&tmp.0.display().to_string()).unwrap();
        let kit = &kits[0];
        let home = crate::model::home_dir();

        assert_eq!(kit.host_mounts.len(), 2);
        assert_eq!(kit.host_mounts[0].path, "/home/agent/.sbx-aws");
        assert_eq!(
            kit.host_mounts[0].host.as_deref(),
            Some(format!("{home}/.local/state/sbx-aws-hub").as_str())
        );
        // #mount: が無いパスは sbx に任せる。宣言されていないパスへの #mount: は使わない。
        assert_eq!(kit.host_mounts[1].path, "/home/agent/.cache");
        assert_eq!(kit.host_mounts[1].host, None);
        assert_eq!(kit.secret_setup.as_deref(), Some("sbx-aws-hub-refresh"));
    }

    #[test]
    fn サイドカーのディレクティブを読み分ける() {
        let tmp = TempDir::new("directives");
        tmp.kit("datadog", Some("kind: mixin\n"));
        std::fs::write(
            tmp.0.join("datadog").join(SECRET_SETUP_FILE),
            "# 説明のコメントは残す\n\
             #secret: mcp:datadog:pat\n\
             #mcp: datadog\n\
             sbx mcp add datadog --url https://example.com/mcp\n\
             sbx secret set mcp:datadog:pat\n",
        )
        .unwrap();

        let kits = scan(&tmp.0.display().to_string()).unwrap();
        let kit = &kits[0];

        assert_eq!(kit.required_secrets, vec!["mcp:datadog:pat"]);
        assert_eq!(kit.required_mcp, vec!["datadog"]);

        // ディレクティブは表示用のコマンドから取り除き、普通のコメントは残す。
        let command = kit.secret_setup.clone().unwrap();
        assert!(command.contains("# 説明のコメントは残す"));
        assert!(command.contains("sbx mcp add datadog"));
        assert!(!command.contains("#secret:"));
        assert!(!command.contains("#mcp:"));
    }

    #[test]
    fn file_ディレクティブで存在を確認する() {
        let tmp = TempDir::new("files");
        tmp.kit("vertex", Some("kind: mixin\n"));
        // 自分自身の descriptor は必ずあるので、あるケースの題材に使う。
        let present = tmp.0.join("vertex").join("vertex.yaml").display().to_string();
        std::fs::write(
            tmp.0.join("vertex").join(SECRET_SETUP_FILE),
            format!("#file: {present}\n#file: /no/such/adc.json\ngcloud auth application-default login\n"),
        )
        .unwrap();

        let kits = scan(&tmp.0.display().to_string()).unwrap();
        let kit = &kits[0];

        assert_eq!(kit.required_files, vec![present, "/no/such/adc.json".into()]);
        assert_eq!(kit.missing_files, vec!["/no/such/adc.json"]);
    }

    #[test]
    fn file_ディレクティブの_チルダ_を展開する() {
        let home = crate::model::home_dir();
        let setup = parse_setup("#file: ~/.config/gcloud/adc.json\n");

        assert_eq!(setup.files, vec![format!("{home}/.config/gcloud/adc.json")]);
        // 絶対パスはそのまま。
        assert_eq!(parse_setup("#file: /etc/hosts\n").files, vec!["/etc/hosts"]);
    }

    #[test]
    fn descriptor_とサイドカーの_secret_は合併して重複しない() {
        let tmp = TempDir::new("union");
        tmp.kit(
            "both",
            Some(
                "kind: mixin\ncapabilities:\n  \
                 - type: com.docker.sandbox/credential@1\n    config: {service: gcp}\n",
            ),
        );
        std::fs::write(
            tmp.0.join("both").join(SECRET_SETUP_FILE),
            "#secret: gcp\n#secret: extra\nsbx secret set gcp\n",
        )
        .unwrap();

        let kits = scan(&tmp.0.display().to_string()).unwrap();
        assert_eq!(kits[0].required_secrets, vec!["gcp", "extra"]);
    }

    #[test]
    fn capabilities_の形が違っても落ちない() {
        let tmp = TempDir::new("badcaps");
        // シーケンスではなくマッピング。
        tmp.kit(
            "a",
            Some("kind: mixin\ncapabilities:\n  type: com.docker.sandbox/credential@1\n"),
        );
        // config.service が無い credential。
        tmp.kit(
            "b",
            Some("kind: mixin\ncapabilities:\n  - type: com.docker.sandbox/credential@1\n"),
        );

        let kits = scan(&tmp.0.display().to_string()).unwrap();
        assert!(kits.iter().all(|k| k.required_secrets.is_empty()));
    }

    #[test]
    fn シンボリックリンクの_kit_も列挙する() {
        let tmp = TempDir::new("symlink");
        let real = TempDir::new("symlink-real");
        real.kit("linked", Some("kind: mixin\n"));
        std::os::unix::fs::symlink(real.0.join("linked"), tmp.0.join("linked")).unwrap();

        let kits = scan(&tmp.0.display().to_string()).unwrap();

        assert_eq!(kits.len(), 1);
        // --kit に渡すパスはリンクのまま（kits ディレクトリ配下）にする。
        assert_eq!(kits[0].path, tmp.dir("linked"));
    }

    #[test]
    fn inside_はシンボリックリンク先の_kit_も通す() {
        let tmp = TempDir::new("inside");
        let real = TempDir::new("inside-real");
        real.kit("linked", Some("kind: mixin\n"));
        std::os::unix::fs::symlink(real.0.join("linked"), tmp.0.join("linked")).unwrap();
        let root = tmp.0.display().to_string();
        let spec = format!("{root}/linked/linked.yaml");

        assert_eq!(
            inside(&root, &spec).unwrap(),
            std::path::PathBuf::from(&spec)
        );
    }

    #[test]
    fn inside_は外と_ドットドット_と相対パスを弾く() {
        let tmp = TempDir::new("outside");
        tmp.kit("a", Some("kind: mixin\n"));
        let root = tmp.0.display().to_string();

        assert!(inside(&root, "/etc/hosts").is_err());
        assert!(inside(&root, &format!("{root}/a/../../etc/hosts")).is_err());
        assert!(inside(&root, "a/a.yaml").is_err());
        // kits ディレクトリそのものは対象外。
        assert!(inside(&root, &root).is_err());
        assert!(inside(&root, &format!("{root}/a/a.yaml")).is_ok());
        // 無いファイルはエラー。
        assert!(inside(&root, &format!("{root}/a/missing")).is_err());
    }

    #[test]
    fn ディレクトリが無ければエラーになる() {
        assert!(scan("/no/such/kits/dir").is_err());
        assert!(scan("  ").is_err());
    }
}
