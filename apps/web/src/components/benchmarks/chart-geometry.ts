/**
 * Pure, deterministic geometry helpers for the Benchmark Visualization panel.
 *
 * No clock, no randomness, no side effects. All functions are pure so they can
 * be unit-tested against the committed `benchmarks/results.json` without a
 * browser or the filesystem.
 *
 * Reference bands come only from `baselines_reference` strings in the loader;
 * nothing here is fabricated.
 */

/** Parsed reference band: `[low, high]` plus an "open-ended" flag for `+` suffixes. */
interface RefBand {
  low: number;
  high: number;
  openEnded: boolean;
}

/** One measured point placed on the chart axes. */
interface ChartPoint {
  mode: string;
  concurrency: number;
  tpsMean: number;
  tpsStdev: number;
  runs: number;
  errors: number;
  transfers: number;
  workload: string;
  batchConfig: Record<string, unknown> | null;
  dbBackendLabel: string;
  x: number; // screen x (0..1)
  y: number; // screen y (0..1, top-down)
  errorBarHalf: number; // half-height of the stdev error bar in y units (0..1)
}

/** A series of points sharing a mode label, plus the axis it uses. */
interface Series {
  mode: string;
  label: string;
  color: string;
  points: ChartPoint[];
}

/** Result of selecting cells to chart. */
interface Selection {
  series: Series[];
  xCategories: number[]; // concurrency values, sorted
  refBands: RefBand[];
}

/** Parsed min/max of all measured tps_mean values across the selected series. */
interface YDomain {
  min: number;
  max: number;
}

/**
 * Mode display label + color, deterministic per mode.
 *
 * Task #23 Stage 2 note: this module is pure geometry and was left
 * code-identical. The rendered palette (accent-family token hues plus
 * per-mode marker shapes and reference-band dash patterns) lives in
 * BenchmarkChart.tsx `seriesStyle()` / `refStyle()`, which supersede these
 * legacy hex fallbacks at paint time — no value below reaches the SVG.
 */
const MODE_STYLE: Record<string, { label: string; color: string }> = {
  mode_a: { label: "Mode A (naive row-lock)", color: "#94a3b8" },
  mode_b: { label: "Mode B (single-transfer WAL)", color: "#3b82f6" },
  mode_c: { label: "Mode C (group-commit WAL)", color: "#22c55e" },
};

/**
 * Parse a TPS range string like "3300-15000" or "42000-48000+" into numeric
 * band bounds. A trailing "+" means open-ended: the high bound is the stated
 * number but the band continues upward, which is flagged via openEnded.
 *
 * Documented parsing:
 *   "3300-15000" → { low: 3300, high: 15000, openEnded: false }
 *   "42000-48000+" → { low: 42000, high: 48000, openEnded: true }
 */
export function parseRefBand(range: string): RefBand {
  const trimmed = range.trim();
  const openEnded = trimmed.endsWith("+");
  const body = openEnded ? trimmed.slice(0, -1).trim() : trimmed;
  const parts = body.split("-").map((s) => s.trim()).filter(Boolean);
  if (parts.length !== 2) {
    throw new Error(`Unparseable reference range: ${range}`);
  }
  const low = Number(parts[0]);
  const high = Number(parts[1]);
  if (!Number.isFinite(low) || !Number.isFinite(high) || low > high) {
    throw new Error(`Invalid reference range bounds: ${range}`);
  }
  return { low, high, openEnded };
}

/**
 * Format a parsed band back into a human label. Open-ended bands show "+"
 * appended to the high value so the "+" is visible rather than dropped.
 */
export function formatBandLabel(low: number, high: number, openEnded: boolean): string {
  const n = (v: number): string => v.toLocaleString("en-US");
  return `${n(low)}-${n(high)}${openEnded ? "+" : ""}`;
}

/** Convert a parsed band into CSS-friendly stops (0..1) given a y-domain. */
export function bandStops(band: RefBand, domain: YDomain): { top: number; bottom: number } {
  // Higher TPS = higher on screen = smaller y. Top of band = high value.
  const top = 1 - (band.high - domain.min) / (domain.max - domain.min);
  const bottom = 1 - (band.low - domain.min) / (domain.max - domain.min);
  return { top: clamp(top), bottom: clamp(bottom) };
}

function clamp(v: number): number {
  return Math.min(1, Math.max(0, v));
}

/** Compute y-domain from a list of tps_mean values, with padding headroom. */
export function computeYDomain(values: number[]): YDomain {
  if (values.length === 0) {
    return { min: 0, max: 1 };
  }
  const min = Math.min(...values);
  const max = Math.max(...values);
  const pad = (max - min) * 0.08 || max * 0.08 || 1;
  return { min: Math.max(0, min - pad), max: max + pad };
}

/**
 * Select cells to chart per the pinned rule:
 * - Mode A / B: every cell where `batch_config === null`.
 * - Mode C: per (workload, concurrency), keep only the cell with the highest
 *   `tps_mean` among that concurrency's batch configs.
 *
 * Returns series keyed by mode, plus sorted concurrency categories.
 */
export function selectSeries(cells: BenchCellInput[]): Series[] {
  const byMode = new Map<string, BenchCellInput[]>();
  for (const c of cells) {
    const arr = byMode.get(c.mode) ?? [];
    arr.push(c);
    byMode.set(c.mode, arr);
  }

  const series: Series[] = [];
  const modeOrder = ["mode_a", "mode_b", "mode_c"];

  for (const mode of modeOrder) {
    const cells = byMode.get(mode);
    if (!cells || cells.length === 0) continue;

    let selected: BenchCellInput[];
    if (mode === "mode_c") {
      selected = selectModeC(cells);
    } else {
      selected = cells.filter((c) => c.batch_config === null);
    }

    const style = MODE_STYLE[mode] ?? { label: mode, color: "#64748b" };
    const points = selected.map((c) => ({
      mode: c.mode,
      concurrency: c.concurrency,
      tpsMean: c.tps_mean,
      tpsStdev: c.tps_stdev,
      runs: c.runs,
      errors: c.errors,
      transfers: c.transfers,
      workload: c.workload,
      batchConfig: c.batch_config,
      dbBackendLabel: c.db_backend_label,
      x: 0,
      y: 0,
      errorBarHalf: 0,
    }));
    series.push({ mode, label: style.label, color: style.color, points });
  }

  return series;
}

function selectModeC(cells: BenchCellInput[]): BenchCellInput[] {
  // Group by (workload, concurrency); keep highest tps_mean per group.
  const best = new Map<string, BenchCellInput>();
  for (const c of cells) {
    const key = `${c.workload}|${c.concurrency}`;
    const cur = best.get(key);
    if (!cur || c.tps_mean > cur.tps_mean) {
      best.set(key, c);
    }
  }
  return Array.from(best.values()).sort((a, b) => a.concurrency - b.concurrency);
}

/**
 * Compute full chart geometry: given selected series, reference bands, the
 * concurrency categories, and a y-domain, lay out points on a 0..1 coordinate
 * grid (x = concurrency category index, y = tps position).
 *
 * Error bar half-height is expressed in y units (0..1) so the chart layer can
 * draw it scaled to pixel space.
 */
export function computeGeometry({
  series,
  refBands,
  yDomain,
}: {
  series: Series[];
  refBands: RefBand[];
  yDomain: YDomain;
}): { series: Series[]; xCategories: number[]; refBandStops: Array<{ band: RefBand; top: number; bottom: number }> } {
  // Collect concurrency categories across all series, sorted.
  const cats = new Set<number>();
  for (const s of series) {
    for (const p of s.points) cats.add(p.concurrency);
  }
  const xCategories = Array.from(cats).sort((a, b) => a - b);

  const xIndex = new Map<number, number>();
  xCategories.forEach((c, i) => xIndex.set(c, i));
  const lastIdx = Math.max(0, xCategories.length - 1);

  for (const s of series) {
    for (const p of s.points) {
      const i = xIndex.get(p.concurrency) ?? 0;
      p.x = lastIdx === 0 ? 0.5 : i / lastIdx; // center single category
      p.y = 1 - (p.tpsMean - yDomain.min) / (yDomain.max - yDomain.min);
      p.y = clamp(p.y);
      const span = yDomain.max - yDomain.min || 1;
      p.errorBarHalf = (p.tpsStdev / 2) / span;
    }
  }

  const refBandStops = refBands.map((b) => ({
    band: b,
    ...bandStops(b, yDomain),
  }));

  return { series, xCategories, refBandStops };
}

/** Minimal input shape accepted by selectSeries / computeGeometry. */
interface BenchCellInput {
  mode: string;
  concurrency: number;
  tps_mean: number;
  tps_stdev: number;
  runs: number;
  errors: number;
  transfers: number;
  workload: string;
  batch_config: Record<string, unknown> | null;
  db_backend_label: string;
}

export type {
  RefBand,
  ChartPoint,
  Series,
  Selection,
  YDomain,
  BenchCellInput,
};
