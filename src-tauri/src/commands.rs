//! フロントエンドから呼ばれる Tauri コマンド。
//!
//! どれも「設定を読む → sbx を呼ぶ」の 2 ステップしかない薄い層にしてある。

use tauri::AppHandle;
use tauri::ipc::Channel;

use crate::kits;
use crate::model::{AppSettings, CreateRequest, Kit, McpServer, Sandbox, SbxInfo};
use crate::sbx::{LogLine, Sbx};
use crate::settings;
use crate::terminal::{self, TerminalInfo};

/// GUI から投げてよいライフサイクル動詞と、常に付けるフラグ。
///
/// stop / prune を UI に出すときは、ここに動詞が載っているので
/// フロント側にボタンを足すだけでよい（Rust 側の変更は不要）。
pub const LIFECYCLE_VERBS: &[(&str, &[&str])] = &[
    // GUI 側で確認ダイアログを出すので、CLI の確認プロンプトは常に飛ばす。
    ("rm", &["--force"]),
    ("stop", &[]),
    ("prune", &["--force"]),
];

fn sbx(app: &AppHandle) -> Result<Sbx, String> {
    Sbx::from_settings(&settings::load(app))
}

#[tauri::command]
pub fn get_settings(app: AppHandle) -> AppSettings {
    settings::load(&app)
}

#[tauri::command]
pub fn save_settings(app: AppHandle, settings: AppSettings) -> Result<AppSettings, String> {
    let normalized = AppSettings {
        kits_dir: settings.kits_dir.trim().to_string(),
        sbx_path: settings.sbx_path.trim().to_string(),
        workspace_root: settings.workspace_root.trim().to_string(),
        terminal: settings.terminal.trim().to_string(),
        herdr_path: settings.herdr_path.trim().to_string(),
        herdr_app_path: settings.herdr_app_path.trim().to_string(),
        terminal_command: settings.terminal_command.trim().to_string(),
        focus_terminal: settings.focus_terminal,
    };
    settings::save(&app, &normalized)?;
    Ok(normalized)
}

#[tauri::command]
pub fn detect_sbx(app: AppHandle) -> Result<SbxInfo, String> {
    let cli = sbx(&app)?;
    let version = cli
        .output(&["version"])
        .unwrap_or_default()
        .lines()
        .next()
        .unwrap_or("")
        .trim()
        .to_string();
    Ok(SbxInfo {
        path: cli.program().display().to_string(),
        version,
    })
}

#[tauri::command]
pub async fn list_sandboxes(app: AppHandle) -> Result<Vec<Sandbox>, String> {
    blocking(move || sbx(&app)?.json::<Vec<Sandbox>>(&["ls"])).await
}

/// 選択できるエージェント名。判定は [`crate::model::parse_agents`] を参照。
#[tauri::command]
pub async fn list_agents(app: AppHandle) -> Result<Vec<String>, String> {
    blocking(move || {
        let value: serde_json::Value = sbx(&app)?.json(&["settings", "ls"])?;
        crate::model::parse_agents(&value)
    })
    .await
}

/// binding を作るため、ターミナルで `sbx create <agent>` を対話的に実行する。
/// 一時 sandbox はスクリプトの最後で消す。使った連携先の名前を返す。
#[tauri::command]
pub async fn open_binding_setup(app: AppHandle, agent: String) -> Result<String, String> {
    blocking(move || {
        let agent = crate::model::validate_agent_name(agent.trim())?.to_string();
        let config = settings::load(&app);
        let sbx = Sbx::from_settings(&config)?;
        let name = crate::model::binding_setup_sandbox(&agent);

        let argv = vec![
            "/bin/sh".to_string(),
            "-c".into(),
            crate::model::BINDING_SETUP_SCRIPT.into(),
            "sh".into(),
            sbx.program().display().to_string(),
            name.clone(),
            agent,
        ];
        let env: Vec<String> = sbx
            .env()
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect();

        terminal::open(&config, &name, None, &argv, &env)
    })
    .await
}

#[tauri::command]
pub fn list_kits(app: AppHandle) -> Result<Vec<Kit>, String> {
    kits::scan(&settings::load(&app).kits_dir)
}

/// 登録済み secret の名前。kit が要求する credentials と突き合わせるのに使う。
///
/// `sbx secret ls` が返すのは有無だけで、期限や refresh 設定は出てこない。
/// command 方式の secret は sbx が `--refresh` に従って取り直すので、
/// ここで見るのは「用意されているか」だけでよい。
#[tauri::command]
pub async fn list_secrets(app: AppHandle) -> Result<Vec<String>, String> {
    blocking(move || {
        let value: serde_json::Value = sbx(&app)?.json(&["secret", "ls"])?;
        crate::model::parse_secret_names(&value)
    })
    .await
}

/// kits ディレクトリの外を読み書きしないための関門。判定は [`kits::inside`] を参照。
fn inside_kits_dir(app: &AppHandle, path: &str) -> Result<std::path::PathBuf, String> {
    kits::inside(&settings::load(app).kits_dir, path)
}

/// kit の spec を原文のまま返す（閲覧専用）。設定された kits ディレクトリの外は読まない。
#[tauri::command]
pub fn read_kit_spec(app: AppHandle, path: String) -> Result<String, String> {
    let target = inside_kits_dir(&app, &path)?;
    std::fs::read_to_string(&target).map_err(|e| format!("{path} を読めませんでした: {e}"))
}

/// kit の host-env を原文のまま返す。無ければ空文字。
#[tauri::command]
pub fn read_kit_host_env(app: AppHandle, kit_dir: String) -> Result<String, String> {
    let dir = inside_kits_dir(&app, &kit_dir)?;
    let file = dir.join(kits::HOST_ENV_FILE);

    match std::fs::read_to_string(&file) {
        Ok(text) => Ok(text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(format!("{} を読めませんでした: {e}", file.display())),
    }
}

/// kit の host-env を書き換える。中身が空なら、ファイルごと消す。
#[tauri::command]
pub fn write_kit_host_env(
    app: AppHandle,
    kit_dir: String,
    content: String,
) -> Result<Vec<String>, String> {
    let dir = inside_kits_dir(&app, &kit_dir)?;
    let file = dir.join(kits::HOST_ENV_FILE);

    if content.trim().is_empty() {
        match std::fs::remove_file(&file) {
            Ok(()) => return Ok(Vec::new()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(format!("{} を削除できませんでした: {e}", file.display())),
        }
    }

    let body = if content.ends_with('\n') {
        content
    } else {
        format!("{content}\n")
    };
    std::fs::write(&file, &body)
        .map_err(|e| format!("{} に書き込めませんでした: {e}", file.display()))?;

    // 保存後に実際に効くキーを返し、画面でそのまま確認できるようにする。
    Ok(crate::model::parse_env(&body)
        .into_iter()
        .map(|(k, _)| k)
        .collect())
}

#[tauri::command]
pub async fn create_sandbox(
    app: AppHandle,
    request: CreateRequest,
    on_log: Channel<LogLine>,
) -> Result<(), String> {
    let args = request.to_args()?;
    // 選んだ kit の host-env を sbx に渡す。claude-vertex のように、
    // サンドボックスではなくホスト側の環境変数を要求するものがある。
    let kit_env = kits::host_env_for(&request.kits);

    blocking(move || {
        let cli = sbx(&app)?.with_extra_env(kit_env);
        let code = cli.stream(&args, |line| {
            let _ = on_log.send(line);
        })?;
        if code == 0 {
            Ok(())
        } else {
            Err(format!("sbx create が終了コード {code} で失敗しました"))
        }
    })
    .await
}

/// ホストに登録済みの MCP サーバー。kit の required_mcp と突き合わせる。
///
/// 登録してあるだけでは足りない。OAuth が要るサーバーは認証を通すまで
/// `status` が `needs-auth` のままで、ゲートウェイは 403 を食う。
/// そのため名前だけでなく状態も返す。
#[tauri::command]
pub async fn list_mcp_servers(app: AppHandle) -> Result<Vec<McpServer>, String> {
    blocking(move || {
        let entries: Option<Vec<McpServer>> = sbx(&app)?.json(&["mcp", "ls"])?;
        Ok(entries.unwrap_or_default())
    })
    .await
}

/// rm / stop / prune をまとめて扱う。許可された動詞かどうかは Rust 側で検証する。
#[tauri::command]
pub async fn run_lifecycle(
    app: AppHandle,
    verb: String,
    targets: Vec<String>,
) -> Result<String, String> {
    let Some((verb, flags)) = LIFECYCLE_VERBS.iter().find(|(v, _)| *v == verb) else {
        return Err(format!("未対応の操作です: {verb}"));
    };

    blocking(move || sbx(&app)?.lifecycle(verb, &targets, flags)).await
}

/// workspace 用のディレクトリを作って絶対パスを返す。既にあればそのまま返す。
#[tauri::command]
pub fn ensure_workspace_dir(app: AppHandle, name: String) -> Result<String, String> {
    let root = settings::load(&app).workspace_root;
    let name = name.trim();
    if root.is_empty() {
        return Err("workspace の作成先が設定されていません".into());
    }
    if name.is_empty() || name.contains('/') {
        return Err("sandbox 名にディレクトリ区切りは使えません".into());
    }

    let path = std::path::Path::new(&root).join(name);
    std::fs::create_dir_all(&path)
        .map_err(|e| format!("{} を作成できませんでした: {e}", path.display()))?;
    Ok(path.display().to_string())
}

/// 設定画面に出す、ターミナル連携先の検出結果。
#[tauri::command]
pub fn detect_terminal(app: AppHandle) -> TerminalInfo {
    terminal::info(&settings::load(&app))
}

/// sandbox をターミナルで開く。実際に使った連携先の名前を返す。
#[tauri::command]
pub async fn open_sandbox_terminal(
    app: AppHandle,
    name: String,
    cwd: Option<String>,
) -> Result<String, String> {
    let name = name.trim().to_string();
    if name.is_empty() {
        return Err("sandbox 名が空です".into());
    }

    blocking(move || {
        let config = settings::load(&app);
        let sbx = Sbx::from_settings(&config)?;
        // この sandbox が使っている kit の host-env を足す。
        let kit_dirs = sandbox_kits(&sbx, &name);
        let sbx = sbx.with_extra_env(kits::host_env_for(&kit_dirs));

        let argv = vec![
            sbx.program().display().to_string(),
            "run".into(),
            "--name".into(),
            name.clone(),
        ];
        let env: Vec<String> = sbx
            .env()
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect();

        terminal::open(&config, &name, cwd.as_deref(), &argv, &env)
    })
    .await
}

/// `sbx inspect` から、その sandbox が使っているローカル kit のパスを得る。
/// 取れなければ空を返す（kit なしの sandbox もある）。
fn sandbox_kits(sbx: &Sbx, name: &str) -> Vec<String> {
    let Ok(value) = sbx.json::<serde_json::Value>(&["inspect", name]) else {
        return Vec::new();
    };
    // 配列で返る版とオブジェクトで返る版の両方を許容する。
    let object = value.get(0).unwrap_or(&value);

    object["kits"]
        .as_array()
        .map(|kits| {
            kits.iter()
                .filter_map(|k| k.as_str())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

#[tauri::command]
pub fn path_exists(path: String) -> bool {
    !path.trim().is_empty() && std::path::Path::new(path.trim()).exists()
}

/// sbx の呼び出しは全部ブロッキングなので、UI スレッドを塞がないよう別スレッドへ逃がす。
async fn blocking<T, F>(f: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, String> + Send + 'static,
{
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| format!("処理を実行できませんでした: {e}"))?
}
