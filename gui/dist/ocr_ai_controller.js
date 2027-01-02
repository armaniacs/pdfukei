// OCR/AI settings, suggestion preview, progress and communication-log controller.
// DOM elements are injected by app.js so the controller is importable and testable.

import {
  DEFAULT_AI_SETTINGS,
  DEFAULT_OCR_SETTINGS,
  applyEngineChoice,
  buildSuggestParams,
  commFinished,
  commStarted,
  createSuggestProgressState,
  formatFallbackReason,
  getSessionApiKey,
  needsEngineChoice,
  normalizeFilenameInput,
  reconcileOcrSettings,
  sanitizeSuggestion,
  saveAiSettings,
  updateSuggestProgress,
} from "./ai_metadata.js";

function optionLabel(text) {
  const opt = document.createElement("option");
  opt.value = text;
  opt.textContent = text;
  return opt;
}

export function createOcrAiController({
  state,
  invoke,
  el,
  staticOcrModelOptions = [],
  appendLog = () => {},
  askOcrEngine = async () => null,
  sessionKey = getSessionApiKey,
  createOption = optionLabel,
}) {
  function setAiStatus(text, isError = false) {
    if (!el.aiStatusLine) return;
    el.aiStatusLine.textContent = text ?? "";
    el.aiStatusLine.classList.toggle("is-error", isError === true);
  }

  function persistAiSettings() {
    saveAiSettings(state.aiSettings);
  }

  function renderOcrEngineOptions() {
    if (state.ocrEngines.length === 0) return;
    if (el.optOcrEngine) {
      el.optOcrEngine.replaceChildren(
        ...state.ocrEngines.map((e) => {
          const opt = createOption(e.id);
          if (e.id === DEFAULT_OCR_SETTINGS.engine) opt.textContent = `${e.id}（推奨）`;
          return opt;
        })
      );
      el.optOcrEngine.value = state.aiSettings.ocr.engine;
    }
    const current = state.ocrEngines.find((e) => e.id === state.aiSettings.ocr.engine);
    if (current && el.optOcrModel) {
      const labels = new Map(staticOcrModelOptions);
      const sameSet =
        labels.size === current.variants.length && current.variants.every((v) => labels.has(v));
      const ordered = sameSet ? staticOcrModelOptions.map(([v]) => v) : current.variants;
      el.optOcrModel.replaceChildren(
        ...ordered.map((v) => {
          const opt = createOption(v);
          opt.textContent = labels.get(v) ?? v;
          return opt;
        })
      );
      el.optOcrModel.value = state.aiSettings.ocr.model;
    }
  }

  async function loadOcrEngines() {
    if (!invoke) return;
    try {
      const engines = await invoke("list_ocr_engines");
      if (!Array.isArray(engines) || engines.length === 0) return;
      state.ocrEngines = engines;
      state.aiSettings = {
        ...state.aiSettings,
        ocr: reconcileOcrSettings(state.aiSettings.ocr, engines),
      };
      persistAiSettings();
      applyAiSettingsToDom();
    } catch {
      // Keep the static fallback options when the backend command is unavailable.
    }
  }

  function syncAiVisibility() {
    const ocrOn = state.aiSettings.ocr.enabled === true;
    const aiOn = state.aiSettings.ai.suggest === true;
    if (el.ocrEngineRow) el.ocrEngineRow.hidden = !ocrOn || state.ocrEngines.length <= 1;
    if (el.ocrModelRow) el.ocrModelRow.hidden = !ocrOn;
    if (el.forceOcrRow) el.forceOcrRow.hidden = !ocrOn;
    if (el.ocrSidecarRow) el.ocrSidecarRow.hidden = !ocrOn;
    if (el.ocrReportRow) el.ocrReportRow.hidden = !ocrOn;
    if (el.aiSettingsBlock) el.aiSettingsBlock.hidden = !aiOn;
    const openai = aiOn && state.aiSettings.ai.provider === "openai-compat";
    if (el.aiOpenaiFields) el.aiOpenaiFields.hidden = !openai;
    if (!aiOn && el.proposalCard) {
      el.proposalCard.hidden = true;
    }
  }

  function applyAiSettingsToDom() {
    const { ocr, ai } = state.aiSettings;
    if (el.optOcr) el.optOcr.checked = ocr.enabled === true;
    renderOcrEngineOptions();
    if (el.optOcrEngine) el.optOcrEngine.value = ocr.engine;
    if (el.optOcrModel) el.optOcrModel.value = ocr.model;
    if (el.optForceOcr) el.optForceOcr.checked = ocr.forceOcr === true;
    if (el.optOcrSidecar) el.optOcrSidecar.checked = ocr.sidecar === true;
    if (el.optSuggest) el.optSuggest.checked = ai.suggest === true;
    if (el.aiProvider) el.aiProvider.value = ai.provider;
    if (el.aiBaseUrl) el.aiBaseUrl.value = ai.baseUrl;
    if (el.aiModel) el.aiModel.value = ai.model;
    if (el.aiKeyEnv) el.aiKeyEnv.value = ai.keyEnv;
    if (el.optApplyRename) el.optApplyRename.checked = ai.applyRename === true;
    if (el.optAiHeuristicRefine) el.optAiHeuristicRefine.checked = ai.heuristicRefine !== false;
    syncAiVisibility();
  }

  function refreshCommBadge() {
    if (!el.commBadge) return;
    const active = state.comm.phase === "active";
    el.commBadge.hidden = !active && state.comm.phase === "idle";
    if (active) {
      const host = state.comm.host ? ` ${state.comm.host}` : "";
      if (el.commBadgeText) {
        el.commBadgeText.textContent = `通信中…${host} (モデル: ${state.comm.model || "?"})`;
      }
    } else if (state.comm.phase === "done") {
      if (el.commBadgeText) {
        el.commBadgeText.textContent =
          state.comm.status != null ? `通信完了 (${state.comm.status})` : "通信終了";
      }
    }
  }

  function refreshSuggestProgress() {
    const sp = state.suggestProgress;
    if (el.aiSuggestProgress) {
      el.aiSuggestProgress.hidden = !sp.active;
    }
    if (sp.active) {
      if (el.aiSuggestProgressText) {
        el.aiSuggestProgressText.textContent = sp.message || "提案を生成しています…";
      }
      const hasPct = typeof sp.percent === "number";
      if (el.aiSuggestProgressPct) {
        el.aiSuggestProgressPct.hidden = !hasPct;
        el.aiSuggestProgressPct.textContent = hasPct ? `${sp.percent}%` : "";
      }
      if (el.aiSuggestProgressBar) {
        el.aiSuggestProgressBar.hidden = !hasPct;
        el.aiSuggestProgressBar.value = hasPct ? sp.percent : 0;
      }
    } else {
      if (el.aiSuggestProgressPct) el.aiSuggestProgressPct.hidden = true;
      if (el.aiSuggestProgressBar) {
        el.aiSuggestProgressBar.hidden = true;
        el.aiSuggestProgressBar.value = 0;
      }
    }
    if (el.btnSuggest) {
      el.btnSuggest.disabled = state.busy || sp.active || !state.selectedPath;
      el.btnSuggest.setAttribute("aria-busy", sp.active ? "true" : "false");
      el.btnSuggest.textContent = sp.active ? "提案を生成中…" : "選択中の提案を確認";
    }
  }

  function renderProposalCard(item, suggestion) {
    if (!el.proposalCard) return;
    if (!suggestion) {
      el.proposalCard.hidden = true;
      return;
    }
    el.proposalCard.hidden = false;
    if (el.proposalFilename) {
      const cleanName = normalizeFilenameInput(suggestion.suggestedFilename);
      el.proposalFilename.value = cleanName;
      el.proposalFilename.title = cleanName;
    }
    if (el.proposalCategory) el.proposalCategory.textContent = suggestion.category || "その他";
    if (el.proposalProvider) {
      el.proposalProvider.textContent = `via ${suggestion.providerUsed || "?"}`;
    }
    if (el.proposalSummary) el.proposalSummary.textContent = suggestion.summary || "";
    if (el.proposalFallback) {
      if (suggestion.fallbackReason) {
        const formatted = formatFallbackReason(suggestion.fallbackReason);
        el.proposalFallback.hidden = false;
        if (el.proposalFallbackSummary) {
          el.proposalFallbackSummary.textContent = formatted.summary;
          if (el.proposalFallbackDetails) {
            el.proposalFallbackDetails.hidden = !formatted.detail;
            el.proposalFallbackDetails.open = false;
          }
          if (el.proposalFallbackRaw) {
            el.proposalFallbackRaw.textContent = formatted.detail ?? "";
          }
        } else {
          el.proposalFallback.textContent = formatted.summary;
        }
      } else {
        el.proposalFallback.hidden = true;
        if (el.proposalFallbackSummary) {
          el.proposalFallbackSummary.textContent = "";
          if (el.proposalFallbackDetails) {
            el.proposalFallbackDetails.hidden = true;
            el.proposalFallbackDetails.open = false;
          }
          if (el.proposalFallbackRaw) {
            el.proposalFallbackRaw.textContent = "";
          }
        } else {
          el.proposalFallback.textContent = "";
        }
      }
    }
    const decision = item ? state.renameDecisions[item.path] : null;
    setAiStatus(
      decision?.mode === "approved"
        ? "承認済み: 実行時にこのファイル名で出力します"
        : decision?.mode === "rejected"
          ? "却下済み: 既定のファイル名で出力します"
          : "内容を確認し、承認または却下してください"
    );
  }

  async function runSuggestPreview() {
    const item = state.queue.find((q) => q.path === state.selectedPath);
    if (!item || !invoke || state.suggestProgress.active) return;
    setAiStatus("");
    if (el.proposalCard) el.proposalCard.hidden = true;
    state.suggestProgress = updateSuggestProgress({
      active: true,
      stage: "prepare",
      message: `PDFを解析しています: ${item.name}`,
    });
    refreshSuggestProgress();
    try {
      const params = buildSuggestParams({
        filePath: item.path,
        options: state.options,
        pageOverrides: item.overrides,
        cleanControls: state.cleanControls,
        ocr: state.aiSettings.ocr,
        ai: state.aiSettings.ai,
        sessionKey: sessionKey(),
      });
      const raw = await invoke("suggest_metadata", params);
      const suggestion = sanitizeSuggestion(raw);
      if (!suggestion) {
        throw new Error("提案の形式が不正です");
      }
      renderProposalCard(item, suggestion);
      appendLog(
        `[AI提案] ${item.name}: ${suggestion.suggestedFilename} [${suggestion.category}] (${suggestion.providerUsed})`
      );
    } catch (err) {
      setAiStatus(`提案の生成に失敗しました: ${err}`, true);
      appendLog(`[AI提案失敗] ${item.name}: ${err}`, "error");
    } finally {
      state.suggestProgress = createSuggestProgressState();
      refreshSuggestProgress();
    }
  }

  async function openCommLog() {
    if (!invoke) return;
    setAiStatus("通信ログフォルダを開いています…");
    try {
      const dir = await invoke("get_ai_comm_log_dir");
      await invoke("reveal_in_finder", { path: dir });
      setAiStatus("");
    } catch (err) {
      setAiStatus(`通信ログを開けませんでした: ${err}`, true);
    }
  }

  function readAiSettingsFromDom() {
    state.aiSettings = {
      ocr: reconcileOcrSettings(
        {
          enabled: el.optOcr?.checked === true,
          engine: el.optOcrEngine?.value || state.aiSettings.ocr.engine,
          model: el.optOcrModel?.value || state.aiSettings.ocr.model,
          engineChosen: state.aiSettings.ocr.engineChosen === true,
          minScore: state.aiSettings.ocr.minScore,
          forceOcr: el.optForceOcr?.checked === true,
          sidecar: el.optOcrSidecar?.checked === true,
        },
        state.ocrEngines
      ),
      ai: {
        suggest: el.optSuggest?.checked === true,
        provider: el.aiProvider?.value ?? "auto",
        baseUrl: el.aiBaseUrl?.value.trim() ?? "",
        model: el.aiModel?.value.trim() ?? "",
        keyEnv: el.aiKeyEnv?.value.trim() || DEFAULT_AI_SETTINGS.keyEnv,
        timeoutSecs: state.aiSettings.ai.timeoutSecs,
        applyRename: el.optApplyRename?.checked === true,
        heuristicRefine: el.optAiHeuristicRefine?.checked !== false,
      },
    };
  }

  async function handleOcrEnabledChange() {
    readAiSettingsFromDom();
    if (state.aiSettings.ocr.enabled && needsEngineChoice(state.aiSettings.ocr)) {
      const picked = await askOcrEngine();
      if (picked) {
        state.aiSettings = {
          ...state.aiSettings,
          ocr: applyEngineChoice(state.aiSettings.ocr, picked, state.ocrEngines),
        };
      }
      applyAiSettingsToDom();
    }
    persistAiSettings();
    syncAiVisibility();
  }

  function handleOcrEngineChange() {
    state.aiSettings.ocr.engine = el.optOcrEngine.value;
    state.aiSettings.ocr.engineChosen = true;
    state.aiSettings.ocr.model = "";
    if (el.optOcrModel) el.optOcrModel.value = "";
    readAiSettingsFromDom();
    state.aiSettings.ocr = reconcileOcrSettings(
      { ...state.aiSettings.ocr, model: "" },
      state.ocrEngines
    );
    renderOcrEngineOptions();
    persistAiSettings();
  }

  function applyNetworkStatusEvent(payload) {
    if (!payload) return;
    if (payload.active) {
      state.comm = commStarted(state.comm, { host: payload.host, model: payload.model });
    } else {
      state.comm = commFinished(state.comm, { status: payload.status ?? null });
    }
    refreshCommBadge();
  }

  function applySuggestProgressEvent(payload) {
    state.suggestProgress = updateSuggestProgress(payload);
    refreshSuggestProgress();
  }

  async function fetchOcrMeasurementReport() {
    if (!invoke) return null;
    try {
      return await invoke("get_ocr_measurement_report");
    } catch {
      return null;
    }
  }

  return {
    setAiStatus,
    persistAiSettings,
    renderOcrEngineOptions,
    loadOcrEngines,
    applyAiSettingsToDom,
    syncAiVisibility,
    refreshCommBadge,
    refreshSuggestProgress,
    renderProposalCard,
    runSuggestPreview,
    openCommLog,
    readAiSettingsFromDom,
    handleOcrEnabledChange,
    handleOcrEngineChange,
    applyNetworkStatusEvent,
    applySuggestProgressEvent,
    fetchOcrMeasurementReport,
  };
}
