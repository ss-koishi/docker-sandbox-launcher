<script lang="ts">
  import { onMount } from 'svelte';
  import {
    detectSbx,
    detectTerminal,
    errorMessage,
    listAgents,
    openBindingSetup
  } from '$lib/api';
  import { settings } from '$lib/settings.svelte';
  import {
    TERMINAL_LABELS,
    type AppSettings,
    type SbxInfo,
    type TerminalInfo,
    type TerminalTarget
  } from '$lib/types';
  import Icon from './Icon.svelte';
  import PathInput from './PathInput.svelte';

  const TERMINAL_OPTIONS: { value: TerminalTarget; label: string }[] = [
    { value: 'auto', label: '自動（Herdr GUI → herdr → Ghostty の順に使えるもの）' },
    { value: 'herdr', label: 'herdr（workspace を作成）' },
    { value: 'herdr-gui', label: 'Herdr（GUI）（space を作成）' },
    { value: 'ghostty', label: 'Ghostty（新しいウィンドウ）' },
    { value: 'custom', label: 'カスタムコマンド' }
  ];

  const CUSTOM_PLACEHOLDER = 'open -na Ghostty.app --args -e {command}';

  type Props = {
    /** 設定が変わったら各画面を読み直してもらう。 */
    onsaved: () => void;
  };

  let { onsaved }: Props = $props();

  /** 保存完了の表示を自動で消すまでの時間。 */
  const NOTICE_MS = 6000;

  let draft = $state<AppSettings>({ ...settings.current });
  let saving = $state(false);
  /** 保存が成功した時刻。null なら未保存。 */
  let savedAt = $state<Date | null>(null);
  let error = $state<string | null>(null);

  let sbx = $state<SbxInfo | null>(null);
  let sbxError = $state<string | null>(null);
  let term = $state<TerminalInfo | null>(null);

  let noticeTimer: ReturnType<typeof setTimeout> | undefined;

  /* ---------- ログイン情報の許可（binding） ---------- */

  let agents = $state<string[]>([]);
  let bindingAgent = $state('claude');
  let bindingError = $state<string | null>(null);
  let bindingBusy = $state(false);
  /** ターミナルを開いた先（表示用）。 */
  let bindingOpened = $state<string | null>(null);

  async function loadAgents() {
    try {
      agents = await listAgents();
      if (!agents.includes(bindingAgent) && agents.length > 0) bindingAgent = agents[0];
    } catch (e) {
      bindingError = errorMessage(e);
    }
  }

  async function startBindingSetup() {
    bindingBusy = true;
    bindingOpened = null;
    try {
      const target = await openBindingSetup(bindingAgent);
      bindingOpened = TERMINAL_LABELS[target as keyof typeof TERMINAL_LABELS] ?? target;
      bindingError = null;
    } catch (e) {
      bindingError = errorMessage(e);
    } finally {
      bindingBusy = false;
    }
  }

  const dirty = $derived(
    (Object.keys(draft) as (keyof AppSettings)[]).some(
      (key) => draft[key] !== settings.current[key]
    )
  );

  onMount(() => {
    void probe();
    void loadAgents();
    return () => clearTimeout(noticeTimer);
  });

  async function probe() {
    try {
      sbx = await detectSbx();
      sbxError = null;
    } catch (e) {
      sbx = null;
      sbxError = errorMessage(e);
    }
    term = await detectTerminal().catch(() => null);
  }

  async function save() {
    saving = true;
    savedAt = null;
    clearTimeout(noticeTimer);
    try {
      await settings.save(draft);
      draft = { ...settings.current };
      error = null;
      savedAt = new Date();
      noticeTimer = setTimeout(() => (savedAt = null), NOTICE_MS);
      onsaved();
      await probe();
    } catch (e) {
      error = errorMessage(e);
    } finally {
      saving = false;
    }
  }

  function revert() {
    draft = { ...settings.current };
    savedAt = null;
    clearTimeout(noticeTimer);
  }
</script>

<div class="head">
  <h1 class="page-title">設定</h1>
  <p class="page-subtitle">kit の置き場と sbx の呼び出し先を指定します</p>
</div>

<section class="surface card">
  <div class="section">
    <h2 class="section-title">場所</h2>

    <div class="field">
      <span class="label">kits ディレクトリ</span>
      <PathInput bind:value={draft.kits_dir} title="kits ディレクトリを選択" />
      <span class="hint">
        直下のサブディレクトリのうち &lt;ディレクトリ名&gt;.yaml（v3 の descriptor）を持つものを
        kit として扱い、sandbox 作成時の選択肢に出します。シンボリックリンクでも構いません。
      </span>
    </div>

    <div class="field">
      <span class="label">workspace の作成先</span>
      <PathInput bind:value={draft.workspace_root} title="workspace の作成先を選択" />
      <span class="hint">作成画面の「〜を作成して使う」でディレクトリを掘る親ディレクトリです。</span>
    </div>

    <div class="field">
      <span class="label">sbx のパス</span>
      <input type="text" bind:value={draft.sbx_path} spellcheck="false" placeholder="（自動検出）" />
      <span class="hint">
        空にすると PATH と Homebrew の標準的な場所から探します。
        {#if sbx}
          現在: <code>{sbx.path}</code>（{sbx.version}）
        {/if}
      </span>
      {#if sbxError}
        <span class="hint danger">{sbxError}</span>
      {/if}
    </div>
  </div>

  <div class="section">
    <h2 class="section-title">ターミナル連携</h2>

    <div class="field">
      <span class="label">開く先</span>
      <select bind:value={draft.terminal}>
        {#each TERMINAL_OPTIONS as opt (opt.value)}
          <option value={opt.value}>{opt.label}</option>
        {/each}
      </select>
      <span class="hint">
        sandbox 一覧の端末ボタンから <code>sbx run --name &lt;名前&gt;</code> を実行する先です。
        {#if term}
          現在の宛先: <strong>{TERMINAL_LABELS[term.effective] ?? term.effective}</strong>
          （herdr: {term.herdr_running ? '稼働中' : '停止'} ／ Herdr GUI:
          {term.herdr_app_running ? 'ウィンドウあり' : 'ウィンドウなし'} ／ Ghostty:
          {term.ghostty_installed ? '導入済み' : '未検出'}）
        {/if}
      </span>
    </div>

    <!-- 開く先の選択に従属する項目なので、入れ子にして親との関係を示す。 -->
    {#if draft.terminal === 'auto' || draft.terminal === 'herdr' || draft.terminal === 'herdr-gui'}
      <div class="subgroup">
        {#if draft.terminal !== 'herdr-gui'}
          <div class="field">
            <span class="label">herdr のパス</span>
            <input
              type="text"
              bind:value={draft.herdr_path}
              spellcheck="false"
              placeholder="（自動検出）"
            />
            <span class="hint">
              sandbox 名のワークスペースを作り、その pane で sbx run を実行します。
              {#if term?.herdr_path}
                現在: <code>{term.herdr_path}</code>
              {/if}
            </span>
          </div>
        {/if}

        {#if draft.terminal !== 'herdr'}
          <div class="field">
            <span class="label">herdr-app のパス</span>
            <input
              type="text"
              bind:value={draft.herdr_app_path}
              spellcheck="false"
              placeholder="（自動検出）"
            />
            <span class="hint">
              Herdr デスクトップアプリに sandbox 名の space を作り、その最初のターミナルで sbx run
              を実行します。ウィンドウが開いていないと使えません。
              {#if term?.herdr_app_path}
                現在: <code>{term.herdr_app_path}</code>
              {/if}
            </span>
          </div>
        {/if}

        <label class="field checkbox">
          <input type="checkbox" bind:checked={draft.focus_terminal} />
          <span>
            開いたあとターミナル側のアプリを前面に出す
            <span class="hint">
              herdr なら Ghostty、Herdr（GUI）なら Herdr を持ち上げます。herdr の TUI を Ghostty
              以外で動かしている場合は外してください。
            </span>
          </span>
        </label>
      </div>
    {/if}

    {#if draft.terminal === 'custom'}
      <div class="subgroup">
        <div class="field">
          <span class="label">カスタムコマンド</span>
          <input
            type="text"
            bind:value={draft.terminal_command}
            spellcheck="false"
            placeholder={CUSTOM_PLACEHOLDER}
          />
          <span class="hint">
            <code>{'{command}'}</code> が実行するコマンドに置き換わり、<code>sh -c</code>
            に渡されます。
          </span>
        </div>
      </div>
    {/if}
  </div>
</section>

<!-- sbx 側の状態を変える操作なので、保存ボタンの対象（アプリの設定）とは分ける。 -->
<section class="surface card binding">
  <div class="section">
    <h2 class="section-title">ログイン情報の許可</h2>
    <div class="field">
      <span class="hint">
        エージェントが <code>sbx secret</code> のログイン情報（anthropic など）を使うには、最初に一度だけ許可が要ります。
        許可しないと sandbox の中でログインできません。ターミナルが開くので、sbx の確認で許可してください。
      </span>
      <div class="row actions">
        <select bind:value={bindingAgent} disabled={bindingBusy}>
          {#each agents as a (a)}
            <option value={a}>{a}</option>
          {/each}
        </select>
        <button type="button" onclick={startBindingSetup} disabled={bindingBusy || agents.length === 0}>
          ターミナルで許可する
        </button>
      </div>
      {#if bindingOpened}
        <span class="hint">{bindingOpened} で開きました。</span>
      {/if}
      {#if bindingError}
        <p class="error">{bindingError}</p>
      {/if}
    </div>
  </div>
</section>

<!-- 保存は設定そのものではなく、設定に対する操作。カードの外に出す。 -->
<div class="footer">
  {#if error}
    <p class="error">{error}</p>
  {/if}

  {#if savedAt}
    <p class="notice">
      <Icon name="check" size={16} />
      <span>
        設定を保存しました
        <span class="muted">（{savedAt.toLocaleTimeString('ja-JP')}）</span>
      </span>
    </p>
  {/if}

  <div class="row actions">
    <button type="button" class="primary" onclick={save} disabled={saving || !dirty}>
      {saving ? '保存中…' : '保存'}
    </button>
    <button type="button" onclick={revert} disabled={saving || !dirty}>元に戻す</button>
    {#if dirty}
      <span class="muted">未保存の変更があります</span>
    {/if}
  </div>
</div>

<style>
  .head {
    margin-bottom: var(--space-group);
  }

  .card {
    padding: 24px 26px;
    max-width: 660px;
  }

  .binding {
    margin-top: var(--space-gap);
  }

  .hint.danger {
    color: var(--red);
  }

  /* 操作群はカードから距離を取り、別のかたまりとして見せる。 */
  .footer {
    max-width: 660px;
    margin-top: var(--space-gap);
  }

  .notice {
    margin: 0 0 var(--space-snug);
  }

  .checkbox {
    flex-direction: row;
    align-items: flex-start;
    gap: 9px;
  }

  .checkbox input {
    margin-top: 4px;
  }

  .checkbox .hint {
    display: block;
    margin-top: 3px;
    color: var(--text-dim);
    font-size: 12px;
    line-height: 1.55;
  }

  .actions {
    gap: 10px;
  }
</style>
