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
      const mx = ev.clientX - rect.left;
      const my = ev.clientY - rect.top;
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

  return (
    <section
      data-testid="benchmark-chart"
      aria-label="Benchmark visualization"
      className="rounded-lg border border-slate-200 bg-white p-5 shadow-sm"
    >
      <div className="flex items-center justify-between gap-2 mb-3">
        <h3 className="text-sm font-semibold text-slate-900">
          Measured TPS vs published reference — {workloadLabel}
        </h3>
        <p className="text-xs text-slate-500 font-mono">
          run_id: {runId} · {dbBackendLabel}
        </p>
      </div>

      <svg
        width={WIDTH}
        height={HEIGHT}
        viewBox={`0 0 ${WIDTH} ${HEIGHT}`}
        role="img"
        aria-labelledby="benchmark-chart-title"
        onMouseMove={handleMouseMove}
        onMouseLeave={handleMouseLeave}
        className="block"
      >
        <title id="benchmark-chart-title">
          Measured TPS by concurrency ({workloadLabel}) with PostgreSQL and TigerBeetle reference bands.
        </title>

        {/* Reference bands (drawn first, behind measured points). */}
        {bandRects.map(({ key, y, height, band }) => {
          const color = key === "postgres" ? "#eab308" : "#ef4444";
          const label = key === "postgres" ? "PostgreSQL reference" : "TigerBeetle reference";
          const bandLabel = formatBandLabel(band.low, band.high, band.openEnded);
          return (
            <g key={key} className="reference-band">
              <rect
                x={MARGIN.left}
                y={y}
                width={plotW}
                height={height}
                fill={color}
                fillOpacity={0.08}
                stroke={color}
                strokeWidth={1.5}
                strokeDasharray="6 4"
                className="hover:cursor-default"
              />
              {/* Hatch lines across the band for visual distinction from measured series. */}
              {Array.from({ length: Math.max(2, Math.floor(plotW / 40)) }).map((_, i) => {
                const hx = MARGIN.left + (i / Math.max(1, Math.floor(plotW / 40) - 1 || 1)) * plotW;
                return (
                  <line
                    key={`hatch-${key}-${i}`}
                    x1={hx}
                    y1={y}
                    x2={hx}
                    y2={y + height}
                    stroke={color}
                    strokeWidth={1}
                    strokeOpacity={0.35}
                  />
                );
              })}
              <text
                x={MARGIN.left + 6}
                y={y + Math.min(height, 14) > 12 ? y + 14 : y + height - 4}
                fill={color}
                fillOpacity={0.9}
                fontSize="10"
                fontWeight="600"
                className="pointer-events-none"
              >
                {label} {bandLabel}{band.openEnded ? " (open-ended +)" : ""}
              </text>
            </g>
          );
        })}

        {/* Measured series: points + stdev error bars. */}
        {geometry.series.map((s) => {
          const style = seriesStyle(s.mode);
          return (
            <g key={s.mode} className="measured-series">
              {s.points.map((p) => {
                const cx = MARGIN.left + p.x * plotW;
                const cy = MARGIN.top + p.y * plotH;
                const errPx = (p.errorBarHalf / ((yDomain.max - yDomain.min) || 1)) * plotH;
                const isHovered = hover?.series.mode === s.mode && hover?.point === p;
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
                      stroke={style.color}
                      strokeWidth={2}
                      strokeOpacity={0.55}
                      className="pointer-events-none"
                    />
                    <circle
                      cx={cx}
                      cy={cy}
                      r={POINT_R}
                      fill={isHovered ? "#ffffff" : style.color}
                      stroke={style.color}
                      strokeWidth={isHovered ? 2.5 : 1.5}
                      className="pointer-events-none"
                    />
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
                  stroke="#94a3b8"
                  strokeWidth={1}
                  className="pointer-events-none"
                />
                <text
                  x={x}
                  y={20}
                  textAnchor="middle"
                  fill="#475569"
                  fontSize="11"
                  className="pointer-events-none"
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
            fill="#475569"
            fontSize="12"
            fontWeight="600"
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
                  stroke="#94a3b8"
                  strokeWidth={1}
                  className="pointer-events-none"
                />
                <text
                  x={-10}
                  y={y + 4}
                  textAnchor="end"
                  fill="#475569"
                  fontSize="10"
                  className="pointer-events-none"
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
            fill="#475569"
            fontSize="12"
            fontWeight="600"
            className="pointer-events-none"
          >
            TPS (mean)
          </text>
        </g>
      </svg>

      {/* Legend: separates measured from published reference. */}
      <div className="mt-4 flex flex-wrap items-center gap-4 text-xs">
        <div className="flex flex-wrap gap-3">
          <span className="font-semibold text-slate-700">ChronosLedger measured:</span>
          {geometry.series.map((s) => {
            const style = seriesStyle(s.mode);
            return (
              <span key={s.mode} className="flex items-center gap-1.5">
                <span
                  className="inline-block w-3 h-3 rounded-full"
                  style={{ backgroundColor: style.color }}
                  aria-hidden="true"
                />
                {s.label}
              </span>
            );
          })}
        </div>
        <div
          data-testid="benchmark-reference-legend"
          className="flex flex-wrap gap-3 border-l border-slate-200 pl-4"
        >
          <span className="font-semibold text-slate-700">Published reference:</span>
          {refBands.map(({ key, band }) => {
            const color = key === "postgres" ? "#eab308" : "#ef4444";
            const label = key === "postgres" ? "PostgreSQL reference" : "TigerBeetle reference";
            return (
              <span key={key} className="flex items-center gap-1.5">
                <span
                  className="inline-block w-3 h-3"
                  style={{
                    backgroundColor: color,
                    border: "1px dashed rgba(0,0,0,0.35)",
                  }}
                  aria-hidden="true"
                />
                {label} {formatBandLabel(band.low, band.high, band.openEnded)}
              </span>
            );
          })}
        </div>
      </div>

      {/* Caption attributing the reference source verbatim. */}
      <p className="mt-3 text-xs text-slate-500">
        Reference bands: {referenceSource}.
      </p>

      {/* Tooltip: full cell metadata. */}
      {hover && (
        <div
          className="absolute z-20 rounded-md border border-slate-200 bg-white p-3 text-xs shadow-lg pointer-events-none"
          style={{
            left:
              (MARGIN.left + hover.point.x * plotW + 10) /
                WIDTH > 0.55
                ? undefined
                : MARGIN.left + hover.point.x * plotW + 10,
            right:
              (MARGIN.left + hover.point.x * plotW + 10) /
                WIDTH > 0.55
                ? 10
                : undefined,
            top: MARGIN.top + hover.point.y * plotH - 60,
          }}
        >
          <div className="font-semibold text-slate-900 mb-1">
            {hover.series.label} · concurrency {formatNum(hover.point.concurrency)}
          </div>
          <dl className="space-y-1 text-slate-600">
            <div className="flex justify-between">
              <dt className="text-slate-500">Workload</dt>
              <dd>{hover.point.workload}</dd>
            </div>
            <div className="flex justify-between">
              <dt className="text-slate-500">Mode</dt>
              <dd>{hover.point.mode}</dd>
            </div>
            <div className="flex justify-between">
              <dt className="text-slate-500">Runs</dt>
              <dd>{formatNum(hover.point.runs)}</dd>
            </div>
            <div className="flex justify-between">
              <dt className="text-slate-500">Errors</dt>
              <dd>{formatNum(hover.point.errors)}</dd>
            </div>
            <div className="flex justify-between">
              <dt className="text-slate-500">Transfers</dt>
              <dd>{formatNum(hover.point.transfers)}</dd>
            </div>
            <div className="flex justify-between">
              <dt className="text-slate-500">TPS mean</dt>
              <dd className="font-mono">{formatTps(hover.point.tpsMean)}</dd>
            </div>
            <div className="flex justify-between">
              <dt className="text-slate-500">TPS stdev</dt>
              <dd className="font-mono">±{formatTps(hover.point.tpsStdev)}</dd>
            </div>
            {hover.point.batchConfig && (
              <div className="flex justify-between">
                <dt className="text-slate-500">Batch config</dt>
                <dd className="text-slate-500 truncate max-w-[140px]">
                  {JSON.stringify(hover.point.batchConfig)}
                </dd>
              </div>
            )}
          </dl>
        </div>
      )}
    </section>
  );
}

function seriesStyle(mode: string): { color: string; label: string } {
  const styles: Record<string, { color: string; label: string }> = {
    mode_a: { color: "#94a3b8", label: "Mode A (naive row-lock)" },
    mode_b: { color: "#3b82f6", label: "Mode B (single-transfer WAL)" },
    mode_c: { color: "#22c55e", label: "Mode C (group-commit WAL)" },
  };
  return styles[mode] ?? { color: "#64748b", label: mode };
}

function yTicks(): number[] {
  // Round-ish TPS ticks spanning 0..60k covering both bands and measured.
  return [0, 5000, 10000, 15000, 20000, 25000, 30000, 35000, 40000, 45000, 50000];
}

function clamp01(v: number): number {
  return Math.min(1, Math.max(0, v));
}
