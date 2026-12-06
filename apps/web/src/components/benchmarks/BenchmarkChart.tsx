"use client";

import { useCallback, useMemo, useState } from "react";
import {
  selectSeries,
  computeGeometry,
  computeYDomain,
  formatBandLabel,
  type BenchCellInput,
  type Series,
  type ChartPoint,
} from "./chart-geometry";

interface BenchmarkChartProps {
  /** Cells for the currently selected workload (all modes). */
  cells: BenchCellInput[];
  /** Which modes are currently enabled. */
  modes: Set<string>;
  /** Reference bands already parsed (postgres, tigerbeetle). */
  refBands: { key: string; band: { low: number; high: number; openEnded: boolean } }[];
  /** Attributed source string for the reference caption. */
  referenceSource: string;
  /** Traceability: run id shown near the chart. */
  runId: string;
  /** Traceability: db backend label. */
  dbBackendLabel: string;
  /** Current workload label for the axis/caption. */
  workloadLabel: string;
}

const MARGIN = { top: 40, right: 120, bottom: 50, left: 70 };
const WIDTH = 760;
const HEIGHT = 360;
const POINT_R = 5;

/**
 * Measured-series visuals. Hue comes from design tokens (via var()) so light
 * and dark themes both hold; every mode ALSO gets a distinct marker shape so
 * the plot survives greyscale printing and colour-vision deficiency. Measured
 * marks are solid; reference bands are dashed quiet hairlines (see refStyle).
 */
type MarkerShape = "circle" | "square" | "diamond";

interface SeriesVisual {
  hue: string;
  marker: MarkerShape;
  label: string;
}

function seriesStyle(mode: string): SeriesVisual {
  const styles: Record<string, SeriesVisual> = {
    mode_a: { hue: "var(--color-ink-subtle)", marker: "circle", label: "Mode A (naive row-lock)" },
    mode_b: { hue: "var(--color-accent)", marker: "square", label: "Mode B (single-transfer WAL)" },
    mode_c: { hue: "var(--color-ok)", marker: "diamond", label: "Mode C (group-commit WAL)" },
  };
  return styles[mode] ?? { hue: "var(--color-ink-muted)", marker: "circle", label: mode };
}

/**
 * Published-reference band visuals. Kept in a separate register from measured
 * series: dashed hairline edges + a whisper tint, never solid marks, so
 * "published" and "measured" are separable at a glance and in greyscale
 * (each band also has its own dash pattern, not only its own hue).
 */
function refStyle(key: string): { label: string; hue: string; dash: string } {
  return key === "postgres"
    ? { label: "PostgreSQL reference", hue: "var(--color-info)", dash: "4 3" }
    : { label: "TigerBeetle reference", hue: "var(--color-danger)", dash: "7 3 1.5 3" };
}

function formatTps(v: number): string {
  return v.toLocaleString("en-US", { minimumFractionDigits: 0, maximumFractionDigits: 2 });
}

function formatNum(v: number): string {
  return v.toLocaleString("en-US");
}

export function BenchmarkChart({
  cells,
  modes,
  refBands,
  referenceSource,
  runId,
  dbBackendLabel,
  workloadLabel,
}: BenchmarkChartProps) {
  const [hover, setHover] = useState<{ point: ChartPoint; series: Series } | null>(null);

  // Build series per pinned rule, then filter to enabled modes.
  const allSeries = useMemo(() => selectSeries(cells), [cells]);
  const series = useMemo(
    () => allSeries.filter((s) => modes.has(s.mode)),
    [allSeries, modes],
  );

  // Y domain across all measured values (all modes, for stable axis even when
  // some modes are toggled off — but computed only from enabled series so the
  // axis tracks what is visible).
  const visibleValues = useMemo(
    () => series.flatMap((s) => s.points.map((p) => p.tpsMean)),
    [series],
  );
  const yDomain = useMemo(() => computeYDomain(visibleValues), [visibleValues]);

  const geometry = useMemo(
    () => computeGeometry({ series, refBands: refBands.map((r) => r.band), yDomain }),
    [series, refBands, yDomain],
  );

  const xCategories = geometry.xCategories; // [16, 64, 128]

  // Y pixel for a value; x pixel for a concurrency category.
  const yFor = useCallback(
    (value: number): number => {
      const span = yDomain.max - yDomain.min || 1;
      const frac = 1 - (value - yDomain.min) / span;
      const clamped = Math.min(1, Math.max(0, frac));
      return MARGIN.top + clamped * (HEIGHT - MARGIN.top - MARGIN.bottom);
    },
    [yDomain],
  );

  const xFor = useCallback(
    (concurrency: number): number => {
      const i = xCategories.indexOf(concurrency);
      if (i === -1) return MARGIN.left + (WIDTH - MARGIN.left - MARGIN.right) / 2;
      const last = xCategories.length - 1;
      const frac = last === 0 ? 0.5 : i / last;
      return MARGIN.left + frac * (WIDTH - MARGIN.left - MARGIN.right);
    },
    [xCategories],
  );

  const handleMouseMove = useCallback(
    (ev: React.MouseEvent<SVGSVGElement>) => {
      const rect = ev.currentTarget.getBoundingClientRect();
      // The SVG scales with its container (viewBox + w-full). Convert pointer
      // coordinates from rendered pixels back into authored viewBox units so
      // the nearest-point hit-test stays exact at any rendered width.
      const scale = rect.width / WIDTH || 1;
      const mx = (ev.clientX - rect.left) / scale;
      const my = (ev.clientY - rect.top) / scale;
      let best: { point: ChartPoint; series: Series; dist: number } | null = null;
      for (const s of geometry.series) {
        for (const p of s.points) {
          const px = MARGIN.left + p.x * (WIDTH - MARGIN.left - MARGIN.right);
          const py = MARGIN.top + p.y * (HEIGHT - MARGIN.top - MARGIN.bottom);
          const dist = Math.hypot(px - mx, py - my);
          if (!best || dist < best.dist) best = { point: p, series: s, dist };
        }
      }
      // Only show tooltip when within ~40px of a point.
      if (best && best.dist < 40) setHover(best);
      else setHover(null);
    },
    [geometry],
  );

  const handleMouseLeave = useCallback(() => setHover(null), []);

  const plotW = WIDTH - MARGIN.left - MARGIN.right;
  const plotH = HEIGHT - MARGIN.top - MARGIN.bottom;

  // Reference band pixel tops/bottoms (y in screen space, top-down).
  const bandRects = refBands.map(({ key, band }) => {
    const span = yDomain.max - yDomain.min || 1;
    const highFrac = 1 - (band.high - yDomain.min) / span;
    const lowFrac = 1 - (band.low - yDomain.min) / span;
    const top = clamp01(highFrac);
    const bottom = clamp01(lowFrac);
    const y = MARGIN.top + top * plotH;
    const height = Math.max(1, (bottom - top) * plotH);
    return { key, y, height, band };
  });

  const hoverStyle = hover ? seriesStyle(hover.series.mode) : null;

  return (
    <section
      data-testid="benchmark-chart"
      aria-label="Benchmark visualization"
      className="rounded-ledger border border-hairline bg-surface p-5"
    >
      <div className="flex flex-wrap items-baseline justify-between gap-2 mb-3">
        <h3 className="text-sm font-semibold text-ink">
          Measured TPS vs published reference — {workloadLabel}
        </h3>
        <p className="text-xs text-ink-subtle font-mono">
          run_id: {runId} · {dbBackendLabel}
        </p>
      </div>

      {/* Width-constrained, scrollable on narrow viewports: the SVG keeps a
          640px floor and scales via viewBox above it, so it never clips — it
          either scales down to fit or pans with the visible affordance below. */}
      <div
        className="ledger-rule mt-1 overflow-x-auto"
        role="region"
        aria-label="Benchmark plot (pannable on narrow screens)"
        tabIndex={0}
      >
        <svg
          viewBox={`0 0 ${WIDTH} ${HEIGHT}`}
          role="img"
          aria-labelledby="benchmark-chart-title"
          onMouseMove={handleMouseMove}
          onMouseLeave={handleMouseLeave}
          className="block h-auto w-full min-w-[640px] max-w-none"
        >
          <title id="benchmark-chart-title">{`Measured TPS by concurrency (${workloadLabel}) with PostgreSQL and TigerBeetle reference bands.`}</title>

          {/* Reference bands (drawn first, behind measured points): dashed
              hairline edges in a quiet register, visually separate from the
              solid measured marks. */}
          {bandRects.map(({ key, y, height, band }) => {
            const ref = refStyle(key);
            const bandLabel = formatBandLabel(band.low, band.high, band.openEnded);
            return (
              <g key={key} className="reference-band">
                <rect
                  x={MARGIN.left}
                  y={y}
                  width={plotW}
                  height={height}
                  style={{ fill: ref.hue }}
                  fillOpacity={0.05}
                  stroke="none"
                />
                <line
                  x1={MARGIN.left}
                  y1={y}
                  x2={MARGIN.left + plotW}
                  y2={y}
                  style={{ stroke: ref.hue }}
                  strokeWidth={1}
                  strokeDasharray={ref.dash}
                />
                <line
                  x1={MARGIN.left}
                  y1={y + height}
                  x2={MARGIN.left + plotW}
                  y2={y + height}
                  style={{ stroke: ref.hue }}
                  strokeWidth={1}
                  strokeDasharray={ref.dash}
                />
                <text
                  x={MARGIN.left + 6}
                  y={y + Math.min(height, 14) > 12 ? y + 14 : y + height - 4}
                  style={{ fill: ref.hue }}
                  fontSize="10"
                  className="font-mono pointer-events-none"
                >
                  {ref.label} {bandLabel}
                  {band.openEnded ? " (open-ended +)" : ""}
                </text>
              </g>
            );
          })}

          {/* Measured series: solid markers + stdev error bars, one distinct
              marker shape per mode (circle / square / diamond) as well as hue. */}
          {geometry.series.map((s) => {
            const style = seriesStyle(s.mode);
            return (
              <g key={s.mode} className="measured-series">
                {s.points.map((p) => {
                  const cx = MARGIN.left + p.x * plotW;
                  const cy = MARGIN.top + p.y * plotH;
                  const errPx = (p.errorBarHalf / ((yDomain.max - yDomain.min) || 1)) * plotH;
                  const isHovered = hover?.series.mode === s.mode && hover?.point === p;
                  const markerFill = { fill: isHovered ? "var(--color-surface)" : style.hue, stroke: style.hue };
                  const markerStroke = isHovered ? 2.5 : 1.5;
                  return (
                    <g
                      key={`${s.mode}-${p.concurrency}`}
                      role="button"
                      tabIndex={-1}
                      onMouseMove={() => setHover({ point: p, series: s })}
                      onMouseLeave={() => setHover(null)}
                      className="cursor-pointer"
                    >
                      <line
                        x1={cx}
                        y1={Math.max(MARGIN.top, cy - errPx)}
                        x2={cx}
                        y2={Math.min(HEIGHT - MARGIN.bottom, cy + errPx)}
                        style={{ stroke: style.hue }}
                        strokeWidth={1.5}
                        strokeOpacity={0.75}
                        className="pointer-events-none"
                      />
                      {style.marker === "square" ? (
                        <rect
                          x={cx - 4.5}
                          y={cy - 4.5}
                          width={9}
                          height={9}
                          style={markerFill}
                          strokeWidth={markerStroke}
                          className="pointer-events-none"
                        />
                      ) : style.marker === "diamond" ? (
                        <rect
                          x={cx - 4.5}
                          y={cy - 4.5}
                          width={9}
                          height={9}
                          transform={`rotate(45 ${cx} ${cy})`}
                          style={markerFill}
                          strokeWidth={markerStroke}
                          className="pointer-events-none"
                        />
                      ) : (
                        <circle
                          cx={cx}
                          cy={cy}
                          r={POINT_R}
                          style={markerFill}
                          strokeWidth={markerStroke}
                          className="pointer-events-none"
                        />
                      )}
                    </g>
                  );
                })}
              </g>
            );
          })}

          {/* X axis: concurrency categories. */}
          <g transform={`translate(0, ${HEIGHT - MARGIN.bottom})`}>
            {xCategories.map((c) => {
              const x = xFor(c);
              return (
                <g key={c} className="axis-tick">
                  <line
                    x1={x}
                    y1={0}
                    x2={x}
                    y2={6}
                    style={{ stroke: "var(--color-hairline-strong)" }}
                    strokeWidth={1}
                    className="pointer-events-none"
                  />
                  <text
                    x={x}
                    y={20}
                    textAnchor="middle"
                    fontSize="11"
                    style={{ fill: "var(--color-ink-muted)" }}
                    className="font-mono pointer-events-none"
                  >
                    {formatNum(c)}
                  </text>
                </g>
              );
            })}
            <text
              x={MARGIN.left + plotW / 2}
              y={MARGIN.bottom - 8}
              textAnchor="middle"
              fontSize="12"
              fontWeight="600"
              style={{ fill: "var(--color-ink-muted)" }}
              className="pointer-events-none"
            >
              Concurrency
            </text>
          </g>

          {/* Y axis: TPS ticks. */}
          <g transform={`translate(${MARGIN.left}, 0)`}>
            {yTicks().map((tick) => {
              const y = yFor(tick);
              return (
                <g key={tick} className="axis-tick">
                  <line
                    x1={-6}
                    y1={y}
                    x2={0}
                    y2={y}
                    style={{ stroke: "var(--color-hairline-strong)" }}
                    strokeWidth={1}
                    className="pointer-events-none"
                  />
                  <text
                    x={-10}
                    y={y + 4}
                    textAnchor="end"
                    fontSize="10"
                    style={{ fill: "var(--color-ink-muted)" }}
                    className="font-mono pointer-events-none"
                  >
                    {formatTps(tick)}
                  </text>
                </g>
              );
            })}
            <text
              x={-MARGIN.left / 2}
              y={MARGIN.top + plotH / 2}
              transform="rotate(-90)"
              textAnchor="middle"
              fontSize="12"
              fontWeight="600"
              style={{ fill: "var(--color-ink-muted)" }}
              className="pointer-events-none"
            >
              TPS (mean)
            </text>
          </g>
        </svg>
      </div>
      {/* Visible pan affordance for the narrow viewports that scroll. */}
      <p className="section-label mt-2 md:hidden" aria-hidden="true">
        ← scroll to pan the full plot →
      </p>

      {/* Legend: separates measured from published reference. Measured markers
          echo the chart's shapes; the reference legend is set in mono to mark
          it as foreign, published data. */}
      <div className="mt-4 flex flex-wrap items-center gap-4 text-xs">
        <div className="flex flex-wrap items-center gap-3">
          <span className="section-label">ChronosLedger measured:</span>
          {geometry.series.map((s) => {
            const style = seriesStyle(s.mode);
            return (
              <span key={s.mode} className="flex items-center gap-1.5 text-ink-muted">
                <MarkerGlyph shape={style.marker} hue={style.hue} size={12} />
                {s.label}
              </span>
            );
          })}
        </div>
        <div
          data-testid="benchmark-reference-legend"
          className="ledger-spine flex flex-wrap gap-3 pl-4"
        >
          <span className="section-label">Published reference:</span>
          {refBands.map(({ key, band }) => {
            const ref = refStyle(key);
            return (
              <span key={key} className="flex items-center gap-1.5 font-mono text-ink-muted">
                <svg width={16} height={10} aria-hidden="true">
                  <line
                    x1={0}
                    y1={5}
                    x2={16}
                    y2={5}
                    style={{ stroke: ref.hue }}
                    strokeWidth={1.5}
                    strokeDasharray={ref.dash}
                  />
                </svg>
                {ref.label} {formatBandLabel(band.low, band.high, band.openEnded)}
              </span>
            );
          })}
        </div>
      </div>

      {/* Caption attributing the reference source verbatim. */}
      <p className="mt-3 text-xs text-ink-subtle">
        Reference bands: {referenceSource}.
      </p>

      {/* Hover readout: an in-flow ledger line (no floating tooltip) so it can
          never clip or drift on scaled/scrolling viewports. Same metadata as
          before; figures are mono and tabular so columns align. */}
      {hover && hoverStyle && (
        <div className="ledger-rule mt-3 flex flex-wrap items-baseline gap-x-5 gap-y-1 pt-3 font-mono text-xs text-ink-muted">
          <span className="inline-flex items-center gap-1.5 font-semibold text-ink">
            <MarkerGlyph shape={hoverStyle.marker} hue={hoverStyle.hue} size={10} />
            {hover.series.label} · concurrency {formatNum(hover.point.concurrency)}
          </span>
          <span>workload {hover.point.workload}</span>
          <span>mode {hover.point.mode}</span>
          <span>runs {formatNum(hover.point.runs)}</span>
          <span>errors {formatNum(hover.point.errors)}</span>
          <span>transfers {formatNum(hover.point.transfers)}</span>
          <span>
            TPS mean <span className="text-ink">{formatTps(hover.point.tpsMean)}</span>
          </span>
          <span>
            TPS stdev <span className="text-ink">±{formatTps(hover.point.tpsStdev)}</span>
          </span>
          {hover.point.batchConfig && (
            <span className="max-w-[240px] truncate">
              batch {JSON.stringify(hover.point.batchConfig)}
            </span>
          )}
        </div>
      )}
    </section>
  );
}

/** Small legend/readout glyph echoing the in-chart marker shape. */
function MarkerGlyph({
  shape,
  hue,
  size,
}: {
  shape: MarkerShape;
  hue: string;
  size: number;
}) {
  const half = size / 2;
  if (shape === "square") {
    return (
      <svg width={size} height={size} aria-hidden="true" className="shrink-0">
        <rect x={1.5} y={1.5} width={size - 3} height={size - 3} style={{ fill: hue }} />
      </svg>
    );
  }
  if (shape === "diamond") {
    return (
      <svg width={size} height={size} aria-hidden="true" className="shrink-0">
        <rect
          x={1.5}
          y={1.5}
          width={size - 3}
          height={size - 3}
          transform={`rotate(45 ${half} ${half})`}
          style={{ fill: hue }}
        />
      </svg>
    );
  }
  return (
    <svg width={size} height={size} aria-hidden="true" className="shrink-0">
      <circle cx={half} cy={half} r={half - 1.5} style={{ fill: hue }} />
    </svg>
  );
}

function yTicks(): number[] {
  // Round-ish TPS ticks spanning 0..60k covering both bands and measured.
  return [0, 5000, 10000, 15000, 20000, 25000, 30000, 35000, 40000, 45000, 50000];
}

function clamp01(v: number): number {
  return Math.min(1, Math.max(0, v));
}
