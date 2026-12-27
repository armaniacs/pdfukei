// Page verdict banner, split override/overlay, and clean-page controls
// workflow (zero-build ES module).
//
// Pure verdict/context/overlay helpers are exported for Node testing;
// DOM-bound rendering, overlay reparenting, and event wiring live in
// `createPageControls` with injected state, elements, and sibling controllers.

import {
  dragContentBoxEdge,
  getCleanModePage,
  getContentBox,
  getPageDewarpMesh,
  getPageDewarpMode,
  getPageRotation,
  hasPageCleanOverrides,
  isNoCleanPage,
  normalizeSelectedOutputPage,
  outputPagesForInputPage,
  resetContentBox,
  resetPageDewarp,
  rotatePage,
  setCleanModePage,
  setNoCleanPage,
  setPageDewarpMesh,
  setPageDewarpMode,
} from "./clean_controls.js";
import { createDewarpMesh } from "./dewarp_mesh.js";
import { activeAfterCard } from "./preview_layout.js";
import {
  actionShortLabel,
  getEffectiveRtl,
  getFilteredPages,
  isManualOverride,
  recalcInspectionCounts,
} from "./queue.js";
import { afterPreviewSlots, inferAxis, overlayState, overrideChoices } from "./split_controls.js";

export const VERDICT_STATUS = new Map([
  ["drop", ["verdict-status is-drop", "ページ削除"]],
  ["left", ["verdict-status is-split", "左のみ出力（右削除）"]],
  ["right", ["verdict-status is-split", "右のみ出力（左削除）"]],
  ["top", ["verdict-status is-split", "上のみ出力（下削除）"]],
  ["bottom", ["verdict-status is-split", "下のみ出力（上削除）"]],
  ["split_tb", ["verdict-status is-split", "上下2分割対象"]],
  ["split", ["verdict-status is-split", "2分割対象"]],
]);

export const MANUAL_OVERRIDE_REASONS = {
  split: "手動指定により2分割",
  split_tb: "手動指定により上下2分割",
  keep: "手動指定により単ページ維持",
  left: "手動指定により左半分のみ出力（右半分を削除）",
  right: "手動指定により右半分のみ出力（左半分を削除）",
  top: "手動指定により上半分のみ出力（下半分を削除）",
  bottom: "手動指定により下半分のみ出力（上半分を削除）",
  drop: "手動指定によりページ削除",
};

export function pageAxisKeyFor(selectedPath, pageNumber) {
  return `${selectedPath}::${pageNumber}`;
}

export function inferPageAxis(pageInfo, globalSplitAxis, storedAxis) {
  const manualAxis = pageInfo.manualOverride?.endsWith("_tb") ||
    pageInfo.manualOverride === "top" ||
    pageInfo.manualOverride === "bottom"
    ? "tb"
    : null;
  return inferAxis(pageInfo, globalSplitAxis, storedAxis ?? manualAxis);
}

export function verdictDisplayModel(pageInfo) {
  const action = pageInfo.action;
  const [statusClass, statusText] = VERDICT_STATUS.get(action) ?? [
    "verdict-status is-keep",
    "単ページ維持",
  ];

  let reasonText;
  if (pageInfo.manualOverride && MANUAL_OVERRIDE_REASONS[pageInfo.manualOverride]) {
    reasonText = MANUAL_OVERRIDE_REASONS[pageInfo.manualOverride];
  } else {
    reasonText = pageInfo.reasonText;
    if (action === "split" && (pageInfo.leftHalfBlank || pageInfo.rightHalfBlank)) {
      const side = pageInfo.rightHalfBlank ? "右半分" : "左半分";
      reasonText += `（${side}はほぼ白紙）`;
    }
    if (action === "split_tb" && (pageInfo.topHalfBlank || pageInfo.bottomHalfBlank)) {
      const side = pageInfo.bottomHalfBlank ? "下半分" : "上半分";
      reasonText += `（${side}はほぼ白紙）`;
    }
  }

  const metaText =
    `${Math.round(pageInfo.displayWidth)}×${Math.round(pageInfo.displayHeight)}pt` +
    ` / 比率 ${pageInfo.aspectRatio.toFixed(2)}` +
    (pageInfo.rotationDegrees ? ` / 回転 ${pageInfo.rotationDegrees}°` : "");

  return {
    statusClass,
    statusText,
    reasonText,
    metaText,
    overrideVal: pageInfo.manualOverride ?? "auto",
  };
}

export function selectedOutputPageForState(state, item, pageInfo) {
  if (!item || !pageInfo) return null;
  const pages = outputPagesForInputPage(item.inspection, pageInfo.pageNumber);
  const key = `${item.path}::${pageInfo.pageNumber}`;
  return normalizeSelectedOutputPage(pages, state.selectedOutputPages[key]);
}

export function contentBoxRectStyle(box) {
  return {
    left: `${box.x0 * 100}%`,
    top: `${box.y0 * 100}%`,
    width: `${(box.x1 - box.x0) * 100}%`,
    height: `${(box.y1 - box.y0) * 100}%`,
  };
}

function isInputElement(target) {
  if (typeof HTMLInputElement !== "undefined") {
    return target instanceof HTMLInputElement;
  }
  return target?.tagName === "INPUT";
}

function isSelectElement(target) {
  if (typeof HTMLSelectElement !== "undefined") {
    return target instanceof HTMLSelectElement;
  }
  return target?.tagName === "SELECT";
}

export function createPageControls({
  state,
  el,
  previewLayout,
  dewarpOverlay,
  previewController,
  speculativeScheduler,
  selectedItem,
  selectedPage,
  renderQueue,
  scheduleReinspect,
  documentRef = typeof document !== "undefined" ? document : undefined,
  windowRef = typeof window !== "undefined" ? window : undefined,
} = {}) {
  function clearPreview() {
    previewController.resetPreviewState();
    previewLayout.finishPreviewPan();
    attachCleanOverlaysToTarget(el.previewCanvasWrap);
    state.previewComparePos = 50;
    previewLayout.hideComparisonStage();
    previewLayout.updateComparisonPosition(50);
    if (el.afterSpreadWrap) {
      el.afterSpreadWrap.hidden = true;
      el.afterSpreadWrap.replaceChildren();
    }
    el.previewCanvasWrap?.classList.remove("is-after-spread");
    if (el.previewImg) el.previewImg.hidden = false;
    el.summaryStrip.hidden = true;
    el.verdictBanner.hidden = true;
    el.previewCanvasWrap.hidden = true;
    el.previewLoading.hidden = true;
    dewarpOverlay.hideDewarpOverlay();
    el.previewEmpty.hidden = false;
    previewLayout.updatePreviewZoomControls();
    el.pageSelect.innerHTML = "";
    el.pageSelect.disabled = true;
    el.pageFilterGroup.disabled = true;
    el.btnPrevPage.disabled = true;
    el.btnNextPage.disabled = true;
    if (el.cleanPageControls) {
      el.cleanPageControls.hidden = true;
      el.cleanPageControls.open = false;
    }
    if (el.cleanPageControlsBadge) el.cleanPageControlsBadge.hidden = true;
    if (el.cleanPageControlsOutputHint) {
      el.cleanPageControlsOutputHint.textContent = "";
      el.cleanPageControlsOutputHint.hidden = true;
    }
    if (el.outputPageSelectRow) el.outputPageSelectRow.hidden = true;
    if (el.cleanBoxOverlay) el.cleanBoxOverlay.hidden = true;
    const badge = documentRef?.getElementById("page-text-badge");
    if (badge) badge.hidden = true;
  }

  function updatePreviewControls() {
    const item = selectedItem();
    if (!item || !item.inspection) {
      clearPreview();
      return;
    }

    recalcInspectionCounts(item);
    const ins = item.inspection;
    const dirLabel = getEffectiveRtl(item, state.options.directionMode) ? "右開き" : "左開き";
    const dropNote = ins.droppedCount > 0 ? ` / 削除 ${ins.droppedCount}件` : "";
    el.summaryStrip.hidden = false;
    el.summaryFile.textContent = ins.fileName;
    el.summaryCounts.textContent = `${ins.inputPages}ページ → ${ins.outputPages}ページ（見開き ${ins.splitCount}件${dropNote} / ${dirLabel}）`;

    const filtered = getFilteredPages(ins, state.filter);
    el.pageFilterGroup.disabled = false;
    el.pageSelect.innerHTML = "";

    if (filtered.length === 0) {
      const opt = documentRef.createElement("option");
      opt.value = "";
      opt.textContent = "該当ページなし";
      el.pageSelect.appendChild(opt);
      el.pageSelect.disabled = true;
      el.btnPrevPage.disabled = true;
      el.btnNextPage.disabled = true;
      el.verdictBanner.hidden = true;
      el.previewCanvasWrap.hidden = true;
      el.previewEmpty.hidden = false;
      previewController.cancelPendingPreview();
      previewLayout.finishPreviewPan();
      previewLayout.updatePreviewZoomControls();
      updateTextBadge(null, 0);
      return;
    }

    if (!filtered.some((p) => p.pageNumber === state.currentPage)) {
      state.currentPage = filtered[0].pageNumber;
    }

    for (const pg of filtered) {
      const opt = documentRef.createElement("option");
      opt.value = String(pg.pageNumber);
      const label = actionShortLabel(pg.action);
      const manual = pg.manualOverride ? "・手動" : "";
      opt.textContent = `P.${pg.pageNumber} / ${ins.inputPages} (${label}${manual})`;
      el.pageSelect.appendChild(opt);
    }

    el.pageSelect.value = String(state.currentPage);
    el.pageSelect.disabled = false;

    const idx = filtered.findIndex((p) => p.pageNumber === state.currentPage);
    el.btnPrevPage.disabled = idx <= 0;
    el.btnNextPage.disabled = idx < 0 || idx >= filtered.length - 1;

    const pageInfo = filtered[idx];
    updateVerdictBanner(pageInfo);
    updateSplitOverlay(item, pageInfo);
    updateTextBadge(item, state.currentPage);
    updateCleanPageControls(item, pageInfo);
  }

  function updateTextBadge(item, pageNumber) {
    let badge = documentRef?.getElementById("page-text-badge");
    if (!badge && documentRef) {
      badge = documentRef.createElement("span");
      badge.id = "page-text-badge";
      badge.className = "text-layer-badge";
      badge.textContent = "テキスト層あり";
      documentRef.querySelector(".page-nav")?.appendChild(badge);
    }
    if (!badge) return;
    const pages = item?.inspection?.textLayer?.pages;
    // The preview pager addresses input pages; match via sourceInputPage
    // (outputPageNumber shifts after splits, so it would misattribute).
    const hasText =
      Array.isArray(pages) && pages.some((pg) => pg?.sourceInputPage === pageNumber);
    badge.hidden = !hasText;
  }

  function pageAxisKey(pageInfo) {
    return pageAxisKeyFor(state.selectedPath, pageInfo.pageNumber);
  }

  function currentPageAxis(pageInfo) {
    return inferPageAxis(
      pageInfo,
      state.options.splitAxis,
      state.pageAxis[pageAxisKey(pageInfo)]
    );
  }

  function renderOverrideChoices(axis, selected) {
    const labels = overrideChoices(axis).map((choice) => {
      const label = documentRef.createElement("label");
      const input = documentRef.createElement("input");
      input.type = "radio";
      input.name = "page-override";
      input.value = choice.value;
      input.checked = choice.value === selected;
      const span = documentRef.createElement("span");
      span.textContent = choice.label;
      label.append(input, span);
      return label;
    });
    const legend = el.pageOverrideGroup.querySelector("legend");
    el.pageOverrideGroup.replaceChildren(...(legend ? [legend] : []), ...labels);
  }

  function updateVerdictBanner(pageInfo) {
    if (!pageInfo) {
      el.verdictBanner.hidden = true;
      return;
    }
    el.verdictBanner.hidden = false;

    const model = verdictDisplayModel(pageInfo);
    el.verdictStatus.className = model.statusClass;
    el.verdictStatus.textContent = model.statusText;
    el.verdictReason.textContent = model.reasonText;
    el.verdictMeta.textContent = model.metaText;

    const axis = currentPageAxis(pageInfo);
    const axisRadio = el.pageAxisGroup.querySelector(`input[name="page-axis"][value="${axis}"]`);
    if (axisRadio) axisRadio.checked = true;

    renderOverrideChoices(axis, model.overrideVal);
  }

  function updateSplitOverlay(item, pageInfo) {
    const view = overlayState(pageInfo, state.options, {
      effectiveRtl: getEffectiveRtl(item, state.options.directionMode),
    });
    if (state.previewMode !== "before" || view.hidden) {
      el.splitOverlay.hidden = true;
      return;
    }

    el.splitOverlay.hidden = false;
    el.splitOverlay.classList.toggle("is-vertical", view.isVertical);
    el.splitOverlay.style.setProperty("--split-pos", `${view.lineOffsetPct}%`);

    el.splitLine.hidden = view.isWholeDrop;
    el.cropMarkTop.hidden = view.isWholeDrop;
    el.cropMarkBottom.hidden = view.isWholeDrop;

    el.overlapBand.style.width = view.isVertical ? "" : `${view.overlapPct}%`;
    el.overlapBand.style.height = view.isVertical ? `${view.overlapPct}%` : "";
    el.overlapBand.hidden = !view.showOverlap;

    el.dropMask.className = "drop-mask";
    el.dropMask.hidden = view.maskClass === "";
    if (view.maskClass) el.dropMask.classList.add(view.maskClass);

    el.badgeLeft.classList.toggle("is-dropped", view.first.dropped);
    el.badgeLeft.textContent = view.first.text;
    el.badgeLeft.hidden = false;
    el.badgeRight.hidden = view.second === null;
    el.badgeRight.classList.toggle("is-dropped", view.second?.dropped === true);
    if (view.second) el.badgeRight.textContent = view.second.text;
  }

  function attachCleanOverlaysToTarget(targetEl) {
    if (!targetEl) return;
    for (const overlay of [el.cleanBoxOverlay, el.dewarpOverlay]) {
      if (overlay && overlay.parentElement !== targetEl) {
        targetEl.appendChild(overlay);
      }
    }
  }

  function activeCleanBoxTargetImg() {
    if (state.previewMode === "after" && state.previewAfterState) {
      return activeAfterCard(el)?.querySelector("img") ?? el.previewImg;
    }
    return el.previewImg;
  }

  function syncAfterCardSelection(outputPage) {
    if (!el.afterSpreadWrap || !state.previewAfterState) return null;
    const multi = state.previewAfterState.slots.length > 1;
    let selectedCard = null;
    for (const card of el.afterSpreadWrap.querySelectorAll(".preview-page-card")) {
      const isMatch = Number(card.dataset.outputPage) === outputPage;
      card.classList.toggle("is-selected", multi && isMatch);
      card.classList.toggle("is-single", !multi);
      card.setAttribute("aria-pressed", multi ? String(isMatch) : "false");
      if (isMatch) selectedCard = card;
    }
    state.previewAfterState.selectedOutputPage = outputPage;
    return selectedCard;
  }

  function updateCleanBoxOverlay(item, outputPageNumber) {
    if (!el.cleanBoxOverlay || !el.cleanBoxRect) return;
    const visible =
      state.previewMode === "after" &&
      item &&
      outputPageNumber != null &&
      !el.previewCanvasWrap.hidden;
    if (visible && state.previewAfterState) {
      const card = syncAfterCardSelection(outputPageNumber);
      attachCleanOverlaysToTarget(card ?? el.previewCanvasWrap);
    } else {
      attachCleanOverlaysToTarget(el.previewCanvasWrap);
    }
    el.cleanBoxOverlay.hidden = !visible;
    if (!visible) return;
    const style = contentBoxRectStyle(getContentBox(state.cleanControls, item.path, outputPageNumber));
    el.cleanBoxRect.style.left = style.left;
    el.cleanBoxRect.style.top = style.top;
    el.cleanBoxRect.style.width = style.width;
    el.cleanBoxRect.style.height = style.height;
  }

  function selectedOutputPageFor(item, pageInfo) {
    return selectedOutputPageForState(state, item, pageInfo);
  }

  function selectedCleanContext() {
    const item = selectedItem();
    if (!item?.inspection) return null;
    const pageInfo = selectedPage(item);
    if (!pageInfo) return null;
    const outputPage = selectedOutputPageFor(item, pageInfo);
    return { item, pageInfo, outputPage };
  }

  function updateCleanPageControls(item, pageInfo) {
    if (!el.cleanPageControls) return;
    if (!item || !pageInfo || !item.inspection) {
      el.cleanPageControls.hidden = true;
      if (el.cleanPageControlsBadge) el.cleanPageControlsBadge.hidden = true;
      if (el.cleanPageControlsOutputHint) {
        el.cleanPageControlsOutputHint.textContent = "";
        el.cleanPageControlsOutputHint.hidden = true;
      }
      updateCleanBoxOverlay(null, null);
      dewarpOverlay.hideDewarpOverlay();
      return;
    }
    el.cleanPageControls.hidden = false;
    const inputPage = pageInfo.pageNumber;
    const outputPages = outputPagesForInputPage(item.inspection, inputPage);
    const outputPage = selectedOutputPageFor(item, pageInfo);
    const slotSpec = afterPreviewSlots(pageInfo, outputPages, state.options, {
      effectiveRtl: getEffectiveRtl(item, state.options.directionMode),
    });
    const slotLabelByPage = new Map(slotSpec.slots.map((s) => [s.outputPageNumber, s.label]));
    if (el.cleanPageControlsOutputHint) {
      if (outputPages.length > 1 && outputPage != null) {
        el.cleanPageControlsOutputHint.textContent =
          slotLabelByPage.get(outputPage) ?? `出力 ${outputPage}`;
        el.cleanPageControlsOutputHint.hidden = false;
      } else {
        el.cleanPageControlsOutputHint.textContent = "";
        el.cleanPageControlsOutputHint.hidden = true;
      }
    }
    if (el.cleanPageControlsBadge) {
      el.cleanPageControlsBadge.hidden = !hasPageCleanOverrides(
        state.cleanControls,
        item.path,
        inputPage,
        outputPages
      );
    }
    if (el.outputPageSelect && el.outputPageSelectRow) {
      const show = outputPages.length > 1;
      el.outputPageSelectRow.hidden = !show;
      el.outputPageSelect.disabled = !show;
      el.outputPageSelect.replaceChildren(
        ...outputPages.map((entry) => {
          const opt = documentRef.createElement("option");
          opt.value = String(entry.outputPageNumber);
          opt.textContent = slotLabelByPage.get(entry.outputPageNumber) ?? `出力 ${entry.outputPageNumber}`;
          return opt;
        })
      );
      if (outputPage != null) el.outputPageSelect.value = String(outputPage);
    }
    const rotation = getPageRotation(state.cleanControls, item.path, inputPage);
    if (el.cleanRotationLabel) el.cleanRotationLabel.textContent = `${rotation}°`;
    if (el.optCleanPageDisable) {
      el.optCleanPageDisable.checked =
        outputPage == null ? false : isNoCleanPage(state.cleanControls, item.path, outputPage);
      el.optCleanPageDisable.disabled = outputPage == null;
    }
    if (el.optCleanPageMode) {
      el.optCleanPageMode.value =
        outputPage == null ? "" : getCleanModePage(state.cleanControls, item.path, outputPage);
      el.optCleanPageMode.disabled = outputPage == null;
    }
    if (el.optDewarpPageMode) {
      const manual =
        outputPage == null ? null : getPageDewarpMesh(state.cleanControls, item.path, outputPage);
      el.optDewarpPageMode.value =
        manual != null
          ? "manual"
          : outputPage == null
            ? ""
            : getPageDewarpMode(state.cleanControls, item.path, outputPage);
      el.optDewarpPageMode.disabled = outputPage == null;
    }
    if (el.btnCleanBoxReset) el.btnCleanBoxReset.disabled = outputPage == null;
    if (el.btnDewarpReset) el.btnDewarpReset.disabled = outputPage == null;
    updateCleanBoxOverlay(item, outputPage);
    dewarpOverlay.refreshDewarpOverlay(item, pageInfo);
  }

  function refreshAfterCleanOverride() {
    const ctx = selectedCleanContext();
    if (!ctx) return;
    speculativeScheduler.cancelForPath();
    updateCleanPageControls(ctx.item, ctx.pageInfo);
    previewController.loadCurrentPagePreview();
    speculativeScheduler.schedule();
  }

  function stepPage(delta) {
    const item = selectedItem();
    if (!item?.inspection) return;
    const filtered = getFilteredPages(item.inspection, state.filter);
    const idx = filtered.findIndex((p) => p.pageNumber === state.currentPage);
    const next = filtered[idx + delta];
    if (!next) return;
    state.currentPage = next.pageNumber;
    updatePreviewControls();
    previewController.loadCurrentPagePreview();
  }

  function bindVerdictEvents() {
    el.pageOverrideGroup.addEventListener("change", (e) => {
      if (!isInputElement(e.target) || e.target.name !== "page-override") return;
      const item = selectedItem();
      if (!item?.inspection) return;
      const mode = e.target.value;
      if (mode === "auto") {
        delete item.overrides[state.currentPage];
      } else if (isManualOverride(mode)) {
        item.overrides[state.currentPage] = mode;
      }
      recalcInspectionCounts(item);
      speculativeScheduler.cancelForPath();
      renderQueue();
      updatePreviewControls();
      previewController.loadCurrentPagePreview();
      speculativeScheduler.schedule();
    });

    el.pageAxisGroup.addEventListener("change", (e) => {
      if (!isInputElement(e.target) || e.target.name !== "page-axis") return;
      const item = selectedItem();
      const pg = selectedPage(item);
      if (!pg) return;
      state.pageAxis[pageAxisKey(pg)] = e.target.value === "tb" ? "tb" : "lr";
      updateVerdictBanner(pg);
    });
  }

  function bindNavigationEvents() {
    el.pageFilterGroup.addEventListener("change", (e) => {
      if (isInputElement(e.target) && e.target.name === "page-filter") {
        state.filter = e.target.value;
        updatePreviewControls();
        previewController.loadCurrentPagePreview();
      }
    });

    el.pageSelect.addEventListener("change", () => {
      state.currentPage = Number(el.pageSelect.value);
      updatePreviewControls();
      previewController.loadCurrentPagePreview();
    });

    el.previewModeGroup?.addEventListener("change", (e) => {
      if (isInputElement(e.target) && e.target.name === "preview-mode") {
        const value = e.target.value;
        state.previewMode = value === "compare" || value === "after" ? value : "before";
        if (state.previewMode === "compare") previewLayout.finishPreviewPan();
        updatePreviewControls();
        previewController.loadCurrentPagePreview();
      }
    });
  }

  function bindCleanPageEvents() {
    el.outputPageSelect?.addEventListener("change", () => {
      const ctx = selectedCleanContext();
      if (!ctx) return;
      const value = Number(el.outputPageSelect.value);
      if (Number.isInteger(value) && value >= 1) {
        state.selectedOutputPages[`${ctx.item.path}::${ctx.pageInfo.pageNumber}`] = value;
      }
      updateCleanPageControls(ctx.item, ctx.pageInfo);
      const alreadyDisplayed =
        state.previewMode === "after" &&
        state.previewAfterState?.slots.some((slot) => slot.outputPageNumber === value);
      if (!alreadyDisplayed) previewController.loadCurrentPagePreview();
    });

    for (const [button, delta] of [
      [el.btnCleanRotateLeft, -90],
      [el.btnCleanRotateRight, 90],
    ]) {
      button?.addEventListener("click", () => {
        const ctx = selectedCleanContext();
        if (!ctx) return;
        state.cleanControls = rotatePage(
          state.cleanControls,
          ctx.item.path,
          ctx.pageInfo.pageNumber,
          delta
        );
        updateCleanPageControls(ctx.item, ctx.pageInfo);
        scheduleReinspect();
      });
    }

    const bindOutputCleanEdit = (target, event, mutate) => {
      target?.addEventListener(event, () => {
        const ctx = selectedCleanContext();
        if (!ctx || ctx.outputPage == null) return;
        state.cleanControls = mutate(ctx, state.cleanControls);
        refreshAfterCleanOverride();
      });
    };

    bindOutputCleanEdit(el.optCleanPageDisable, "change", (ctx, cleanControls) =>
      setNoCleanPage(
        cleanControls,
        ctx.item.path,
        ctx.outputPage,
        el.optCleanPageDisable.checked === true
      )
    );

    bindOutputCleanEdit(el.optCleanPageMode, "change", (ctx, cleanControls) =>
      setCleanModePage(
        cleanControls,
        ctx.item.path,
        ctx.outputPage,
        el.optCleanPageMode.value
      )
    );

    bindOutputCleanEdit(el.btnCleanBoxReset, "click", (ctx, cleanControls) =>
      resetContentBox(cleanControls, ctx.item.path, ctx.outputPage)
    );

    bindOutputCleanEdit(el.optDewarpPageMode, "change", (ctx, cleanControls) => {
      const value = el.optDewarpPageMode.value;
      if (value === "manual") {
        const current =
          dewarpOverlay.displayedDewarpMesh(ctx.item, ctx.outputPage) ??
          createDewarpMesh(state.options.clean.dewarpDepth);
        return setPageDewarpMesh(cleanControls, ctx.item.path, ctx.outputPage, current);
      }
      if (value === "auto" || value === "off") {
        return setPageDewarpMode(cleanControls, ctx.item.path, ctx.outputPage, value);
      }
      return resetPageDewarp(cleanControls, ctx.item.path, ctx.outputPage);
    });

    bindOutputCleanEdit(el.btnDewarpReset, "click", (ctx, cleanControls) =>
      resetPageDewarp(cleanControls, ctx.item.path, ctx.outputPage)
    );
  }

  function bindCleanBoxDragEvents() {
    for (const handle of documentRef?.querySelectorAll(".clean-box-handle") ?? []) {
      handle.addEventListener("pointerdown", (e) => {
        const ctx = selectedCleanContext();
        if (state.previewMode !== "after" || !ctx || ctx.outputPage == null) return;
        e.preventDefault();
        const edge = handle.dataset.edge;
        if (!edge) return;
        const onMove = (ev) => {
          const targetImg = activeCleanBoxTargetImg();
          if (!targetImg) return;
          const rect = targetImg.getBoundingClientRect();
          if (rect.width <= 0 || rect.height <= 0) return;
          const nx = (ev.clientX - rect.left) / rect.width;
          const ny = (ev.clientY - rect.top) / rect.height;
          const value = edge === "left" || edge === "right" ? nx : ny;
          state.cleanControls = dragContentBoxEdge(
            state.cleanControls,
            ctx.item.path,
            ctx.outputPage,
            edge,
            value
          );
          updateCleanBoxOverlay(ctx.item, ctx.outputPage);
        };
        const onUp = () => {
          windowRef?.removeEventListener("pointermove", onMove);
          windowRef?.removeEventListener("pointerup", onUp);
          speculativeScheduler.cancelForPath();
          updateCleanPageControls(ctx.item, ctx.pageInfo);
          previewController.loadCurrentPagePreview();
          speculativeScheduler.schedule();
        };
        windowRef?.addEventListener("pointermove", onMove);
        windowRef?.addEventListener("pointerup", onUp);
      });
    }
  }

  function bindPagerEvents() {
    el.btnPrevPage.addEventListener("click", () => stepPage(-1));
    el.btnNextPage.addEventListener("click", () => stepPage(1));

    windowRef?.addEventListener("keydown", (e) => {
      if (isInputElement(e.target) || isSelectElement(e.target)) return;
      if (e.key === "ArrowLeft") stepPage(-1);
      if (e.key === "ArrowRight") stepPage(1);
    });
  }

  return {
    clearPreview,
    updatePreviewControls,
    updateTextBadge,
    updateVerdictBanner,
    pageAxisKey,
    currentPageAxis,
    renderOverrideChoices,
    updateSplitOverlay,
    attachCleanOverlaysToTarget,
    activeCleanBoxTargetImg,
    syncAfterCardSelection,
    updateCleanBoxOverlay,
    selectedOutputPageFor,
    selectedCleanContext,
    updateCleanPageControls,
    refreshAfterCleanOverride,
    stepPage,
    bindVerdictEvents,
    bindNavigationEvents,
    bindCleanPageEvents,
    bindCleanBoxDragEvents,
    bindPagerEvents,
  };
}
