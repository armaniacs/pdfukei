# Docs Site Redesign Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use subagent-driven-development or executing-plans to implement this plan task-by-task. Steps use checkbox (`- [x]`) syntax for tracking.

**Goal:** GitHub Pages を日英各 3 ページへ作り直し、README と CONTRIBUTING を読者別に整理する。

**Architecture:** ビルド不要の静的 HTML。`docs/` が日本語、`docs/en/` が英語で、CSS・JS・画像は共用する。日英のずれとリンク切れは `tests/docs_site.rs` で検出する。

**Tech Stack:** HTML / CSS / ES Modules、Rust（std と既存の clap のみ）

**Spec:** `pbi/2026-12-08-02-docs-site-redesign-design.md`

## Global Constraints
- 作業ブランチは `docs/site-redesign`。push と PR 作成はオーナーに確認してから。
- 依存クレート、npm パッケージ、ビルド工程を追加しない。絵文字を使わない。
- ドキュメントは最新仕様だけを書く（経緯、issue 番号、移行履歴を書かない。CHANGELOG は除く）。
- 記載する動作はコードか実行結果で確認する。
- テーマ（`docs/styles.css` の色変数、朱色の裁断ライン）は変えない。
- `git add` は対象ファイルを個別に指定する。issue ボタンの PBI とバックログの変更は含めない。

## File Structure
| ファイル | 役割 |
| --- | --- |
| `tests/docs_site.rs`（新規） | 日英の一致、リンク切れ、CLI オプションの検証 |
| `docs/index.html` `docs/guide.html` `docs/cli.html` | 日本語ページ（`cli.html` は新規） |
| `docs/en/*.html`（新規 3 枚） | 英語ページ |
| `docs/styles.css` `docs/site.js` | 共用。JS はヘッダーのスクロール表示だけ残す |
| `README.md` `CONTRIBUTING.md` `CHANGELOG.md` | 読者別の整理 |
| `Cargo.toml` | `exclude` に `tests/docs_site.rs` を追加 |

---

### Task 1: 検証テスト

**Files:** Create `tests/docs_site.rs` / Modify `Cargo.toml`

- [x] **Step 1: テストを書く**

```rust
//! GitHub Pages guard: JA/EN parity, internal links, and CLI option parity.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use clap::CommandFactory;
use pdfukei::cli::Cli;

const PAGES: [&str; 3] = ["index.html", "guide.html", "cli.html"];

fn docs() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("docs")
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
}

/// Values of every ` name="..."` attribute.
fn attrs(html: &str, name: &str) -> Vec<String> {
    let needle = format!(" {name}=\"");
    html.split(&needle)
        .skip(1)
        .filter_map(|rest| rest.split('"').next())
        .map(str::to_string)
        .collect()
}

/// Command block contents without comment lines, which are translated.
fn commands(html: &str) -> Vec<String> {
    html.split("<pre class=\"cmd-block\"><code>")
        .skip(1)
        .filter_map(|rest| rest.split("</code></pre>").next())
        .map(|block| {
            block
                .lines()
                .filter(|l| !l.trim_start().starts_with('#') && !l.trim().is_empty())
                .collect::<Vec<_>>()
                .join("\n")
        })
        .collect()
}

#[test]
fn japanese_and_english_pages_match() {
    for page in PAGES {
        let ja = read(&docs().join(page));
        let en = read(&docs().join("en").join(page));
        assert!(ja.contains("<html lang=\"ja\">"), "{page}: lang=ja");
        assert!(en.contains("<html lang=\"en\">"), "en/{page}: lang=en");
        assert_eq!(attrs(&ja, "id"), attrs(&en, "id"), "{page}: ids differ");
        assert_eq!(commands(&ja), commands(&en), "{page}: commands differ");
    }
}

#[test]
fn internal_links_and_assets_resolve() {
    let mut broken = Vec::new();
    for dir in [docs(), docs().join("en")] {
        for page in PAGES {
            let path = dir.join(page);
            let html = read(&path);
            for link in attrs(&html, "href").into_iter().chain(attrs(&html, "src")) {
                if link.contains("://") || link.starts_with("mailto:") {
                    continue;
                }
                let (file, anchor) = link.split_once('#').unwrap_or((&link, ""));
                let mut target = if file.is_empty() { path.clone() } else { dir.join(file) };
                if target.is_dir() {
                    target = target.join("index.html");
                }
                let ok = target.is_file()
                    && (anchor.is_empty() || attrs(&read(&target), "id").iter().any(|i| i == anchor));
                if !ok {
                    broken.push(format!("{}: {link}", path.display()));
                }
            }
        }
    }
    assert!(broken.is_empty(), "broken links: {broken:#?}");
}

#[test]
fn cli_page_option_table_matches_cli() {
    let expected: BTreeSet<String> = Cli::command()
        .get_arguments()
        .filter_map(|a| a.get_long().map(|l| format!("--{l}")))
        .collect();
    for page in [docs().join("cli.html"), docs().join("en/cli.html")] {
        let html = read(&page);
        let table = html
            .split("id=\"options\"")
            .nth(1)
            .and_then(|s| s.split("</table>").next())
            .unwrap_or_else(|| panic!("{}: missing options table", page.display()));
        let documented: BTreeSet<String> = table
            .split("--")
            .skip(1)
            .map(|s| {
                let name: String = s
                    .chars()
                    .take_while(|c| c.is_ascii_lowercase() || *c == '-')
                    .collect();
                format!("--{name}")
            })
            .filter(|f| f.len() > 2)
            .collect();
        assert_eq!(documented, expected, "{}", page.display());
    }
}
```

`id="options"` の節には HTML コメントや CSS 変数など、`--` を含む他の文字列を置かない。

- [x] **Step 2:** `Cargo.toml` の `exclude` に `"tests/docs_site.rs",` を追加する。
- [x] **Step 3:** `cargo test -p pdfukei --test docs_site` を実行する。`cli.html` と `en/` がないので 3 件とも失敗することを確認する。コミットは Task 5 で行う。

---

### 共通のページ骨格（Task 2 から 5）

`data-ja` / `data-en` 属性は使わず、本文を直接書く。ヘッダーは全ページで次の形にする。

```html
<header class="site-header solid">
  <div class="header-inner">
    <a href="index.html" class="brand-link">pdfukei</a>
    <div class="nav-right">
      <nav class="nav-links" aria-label="Main navigation">
        <a href="index.html">概要</a>
        <a href="guide.html">利用ガイド</a>
        <a href="cli.html">CLI</a>
        <a href="https://github.com/armaniacs/pdfukei">GitHub</a>
        <a href="en/index.html" lang="en" hreflang="en">English</a>
      </nav>
    </div>
  </div>
</header>
```

- `brand-link` 内には現行ページの SVG ロゴを残す。現在のページのリンクに `aria-current="page"` を付ける。
- 概要ページのヘッダーは `solid` を外す。
- 英語版は `<html lang="en">`、`../styles.css`、`../assets/...`、言語リンクは `../<同じページ>`（`lang="ja"`、表示は `日本語`）。
- コマンドは必ず `<pre class="cmd-block"><code>...</code></pre>` で書く（テストがこの形を読む）。
- 本文は現行ページの文章を流用し、下の ID と内容に並べ替える。

### Task 2: 概要ページと共用ファイル

**Files:** Modify `docs/index.html` `docs/styles.css` `docs/site.js`

- [x] **Step 1:** `docs/site.js` を次の内容にする。

```js
// Adds a separator to the transparent header once the page scrolls.
const header = document.querySelector(".site-header:not(.solid)");
if (header) {
  const update = () => header.classList.toggle("scrolled", window.scrollY > 12);
  update();
  window.addEventListener("scroll", update, { passive: true });
}
```

- [x] **Step 2:** `docs/index.html` を次の順に作り直す。

| ID | 内容 | 使うクラス |
| --- | --- | --- |
| `top` | 見出し、一文、`releases/latest` へのボタン、ガイドへのボタン、`shot-spread.png` | `hero-surface` `hero-actions` `mac-frame` |
| `problems` | 見開きの混在 / 白紙の片面（`shot-cover-blank.png`）/ 解答用紙（`shot-answer-sheet.png`） | `band` `feature-row` |
| `steps` | ドロップ、確認、実行の 3 項目 | `principles-grid` |
| `install` | macOS と Windows。先にアーカイブの手順、下に Homebrew / Scoop のコマンド | `install-paths` `cmd-block` |
| `trust` | 無劣化、ローカル処理、Apache-2.0。末尾に `guide.html#first-launch` へのリンク | `principles-grid` |

- [x] **Step 3:** 使わなくなった CSS（`.stage-showcase` `.stage-controls` `.stage-note` `.segmented`）を、`grep -rn` で参照がないことを確認してから削除する。`.nav-links` が幅 375px で折り返せるようにする。

### Task 3: 利用ガイド

**Files:** Modify `docs/guide.html`

- [x] **Step 1:** 目次（`guide-toc`）と本文を次の順にする。既存の ID は保つ。

| 章 | ID | 内容 |
| --- | --- | --- |
| 1 導入と初回起動 | `install` `package-managers` `first-launch` | 対応環境表、アーカイブ、Homebrew / Scoop、Gatekeeper / SmartScreen |
| 2 基本の流れ | `workflow` | 追加、確認、実行、`<名前>_single.pdf` |
| 3 判定を確認して直す | `review` `direction` `blank-drop` `answer-sheet` `manual-override` | 出力順、白紙削除、解答用紙、6 択の切替、ノドの重なり（`shot-overlap.png`） |
| 4 一括処理と出力先 | `batch-metadata` | 一括処理、Finder / エクスプローラー表示、メタデータ、設定の自動保存・復元 |
| 5 困ったとき | `troubleshooting` `feedback` | 下の表と issue の案内 |
| 末尾 | `verify-release` `build-from-source` `cli-link` | `<details class="dev-source-build">` で折りたたむ。CLI は `cli.html` へ |

設定の自動保存（`gui/dist/settings.js` が根拠）: 出力順、画像認識、白紙削除、比率、重なり、ノドのしきい値、出力先フォルダを保存して次回に復元する。保存した出力先がなくなっていれば「元PDFと同じフォルダ」に戻る。「初期値に戻す」の効果範囲は `gui/dist/app.js` の `btn-reset-options` の処理を読んで書く。

困ったとき（対処の向きは `src/detector/mod.rs` の判定条件で確認してから書く）:

| 症状 | 対処 |
| --- | --- |
| 見開きが分割されない | そのページで「2分割」。多くのページなら「アスペクト比しきい値」を下げるか「ノド標準偏差の上限」を上げる |
| 分割したくないページが分割される | そのページで「単ページ」。「画像認識で中央ノド・解答用紙を判定」がオンか確認する |
| 必要なページが削除される | そのページで「単ページ」か「2分割」。または白紙の自動削除をオフ |
| 起動できない | `#first-launch` の手順 |

`feedback` には `https://github.com/armaniacs/pdfukei/issues/new` へのリンクを置き、版（タイトル横の表示）、OS、設定、起きたことを書くよう案内する。issue は公開されるので、ファイル名などの個人的な情報は書かないと添える。

### Task 4: CLI ページ

**Files:** Create `docs/cli.html`

- [x] **Step 1:** `guide-layout` を使い、次の ID で作る。

| ID | 内容 |
| --- | --- |
| `install` | `cargo install pdfukei`（Rust 1.85 以降）、Homebrew、Scoop、Releases のアーカイブ |
| `examples` | README の使用例 4 つと `pdfukei --keep-pages 1,9 --drop-blank exam.pdf` |
| `options` | `src/cli.rs` の全オプションの表（`spec-table`）。README の表と同じ説明 |
| `gui-differences` | 白紙の自動削除は CLI では `--drop-blank` 指定時のみ（GUI は初期状態でオン）。CLI は 1 回に 1 ファイル |

- [x] **Step 2:** `cargo run -p pdfukei -- --help` の出力と表を見比べる。

### Task 5: 英語ページ

**Files:** Create `docs/en/index.html` `docs/en/guide.html` `docs/en/cli.html`

- [x] **Step 1:** 3 ページを同じ ID と同じコマンドで英訳する。アプリの画面は日本語のみと書き、ボタン名は `「2分割」(Split)` のように併記する。
- [x] **Step 2:** `cargo test -p pdfukei --test docs_site` が 3 件とも PASS することを確認する。
- [x] **Step 3:** コミットする。

```bash
git add tests/docs_site.rs Cargo.toml docs/index.html docs/guide.html docs/cli.html docs/en/index.html docs/en/guide.html docs/en/cli.html docs/styles.css docs/site.js
git commit -m "docs: GitHub Pagesを日英別の3ページ構成に刷新"
```

### Task 6: README、CONTRIBUTING、CHANGELOG

**Files:** Modify `README.md` `CONTRIBUTING.md` `CHANGELOG.md`

- [x] **Step 1:** README を、概要と Pages へのリンク / 特徴 / インストール / CLI の使い方とオプション表 / 対応環境と OS 差 / 要望・不具合とライセンス の順にする。
  - 特徴に追加: 縦書き・横書きの自動判定、解答用紙の保護、白紙のページ・片面の削除（`--drop-blank`）。
  - 削除: 初回公開のメモ、`make` と GUI ビルドの節。GUI は数行にして `https://armaniacs.github.io/pdfukei/guide.html` へ案内する。
  - `[LICENSE](LICENSE)` は `https://github.com/armaniacs/pdfukei/blob/main/LICENSE` にする。
- [x] **Step 2:** CONTRIBUTING に、README から外したソースビルド、GUI の起動とビルド、`make` の一覧を移し、次の節を足す。

```markdown
## リリース

`v*` タグを push すると、GitHub Releases、Scoop、Homebrew Tap、crates.io へ公開されます。

crates.io の初回公開だけは手動です。

1. `cargo login` のあと `cargo publish --locked -p pdfukei` を実行する
2. crates.io の pdfukei の Settings、Trusted Publishing で、リポジトリ `armaniacs/pdfukei`、ワークフロー `release.yml` を登録する
```

  書く前に `.github/workflows/release.yml` で公開先と、environment の指定の有無を確認する（指定があれば登録内容に含める）。

- [x] **Step 3:** CHANGELOG の `[Unreleased]` に追記する。

```markdown
### Changed
- GitHub Pages を日英別の「概要」「利用ガイド」「CLI」の 3 ページ構成に刷新し、困ったときの対処と GitHub issue の案内を追加
- README を CLI 利用者向けに整理し、開発・リリース手順を CONTRIBUTING へ移動
```

- [x] **Step 4:** `cargo test -p pdfukei --test cli_help_parity` が PASS することを確認してコミットする。

```bash
git add README.md CONTRIBUTING.md CHANGELOG.md pbi/2026-12-08-02-docs-site-redesign-plan.md
git commit -m "docs: READMEとCONTRIBUTINGを読者別に整理"
```

### Task 7: 最終確認

- [x] **Step 1:** `make ci` がパスする。
- [x] **Step 2:** `cargo package --list -p pdfukei --locked` に `tests/docs_site.rs` がなく、`cargo publish --dry-run --locked -p pdfukei` が成功する。
- [x] **Step 3:** `python3 -m http.server --directory docs 8000` で配信し、6 ページをライト、ダーク、幅 375px で確認する。
- [x] **Step 4:** `docs/assets/` の 5 枚を現行の `gui/dist/index.html` と見比べる。大きく違うものがあればオーナーに相談する。
- [x] **Step 5:** 結果を報告し、push と PR 作成の可否を確認する。
