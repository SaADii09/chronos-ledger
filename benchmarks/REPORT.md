# ChronosLedger Benchmark Report

Run: `2026-12-04T01:04:54Z` · Environment: `windows (x86_64)` · CPU: `Intel(R) Core(TM) i7-7820HQ CPU @ 2.90GHz` (8 cores) · RAM: `unknown` · Storage: `unknown` · Rust: `rustc 1.99.1 (58cf8f9c3 2026-10-13)` · DB backend: `sqlite_fallback`

## REFERENCE (PUBLISHED BASELINES — NOT OUR MEASUREMENTS)

Source: Published PostgreSQL vs TigerBeetle OLTP benchmarks

| Baseline System | Workload Pattern | Published Throughput / Latency | Bottleneck / Mechanism |
|---|---|---|---|
| **PostgreSQL OLTP** (row-locking `SELECT ... FOR UPDATE` / tuned) | Uniform double-entry transfers | ~3,300 – 15,000 TPS | Synchronous `fsync()` calls consume ~80–90% of wall-clock time under write load |
| **PostgreSQL OLTP** | High-contention **Zipfian skew** (hot treasury/fee accounts) | Sharp collapse due to row-lock serialization | Multiple transactions wait sequentially on the same account row lock |
| **TigerBeetle** (specialized state machine) | Single-node batched double-entry | ~42,000 – 48,000+ TPS local | Deterministic batching + sequential I/O |
| **TigerBeetle vs. PostgreSQL** | Heavy Zipfian hotspot skew | ~4.6x higher throughput vs. Postgres under skew | Eliminates row-lock thrashing via deterministic transfer queues |

The bands above are citations from `BENCHMARKS.md` §1 and §4. They are **not** measurements from this machine and must never be quoted as ChronosLedger results.

## MEASURED (THIS RUN)

Parameters actually run: accounts=10000; transfers/cell=2000; runs/cell=3; concurrency=[16, 64, 128]; modes A (naive SQLite row-lock baseline), B (single-transfer WAL), C (group-commit WAL, batch configs (1,0)/(64,100)/(256,100)/(1024,1000)); warm-up 2000 transfers/mode discarded first. The BENCHMARKS.md §2 full-scale matrix (100,000 transfers/cell) is a long-running job suited to CI (Step 8) and was NOT run here.

### Uniform workload (10,000 accounts)

| accounts | batch_config | concurrency | db_backend_label | errors | mode | p50_ms | p95_ms | p99_ms | runs | tps_mean | tps_median | tps_stdev | transfers | workload |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| 10000 | - | 16 | sqlite_fallback | 0 | mode_a | 171.85475 | 212.52072499999997 | 384.0228739999987 | 3 | 74.62066201453335 | 73.36201744198104 | 2.0318656200558363 | 2000 | uniform |
| 10000 | - | 16 | engine_wal | 0 | mode_b | 9.4772 | 12.888304999999999 | 16.331905000000003 | 3 | 1831.5928660903821 | 1836.8527585257752 | 37.191016770278665 | 2000 | uniform |
| 10000 | {"batch_max":1,"window_us":0} | 16 | engine_wal | 0 | mode_c | 52.0496 | 64.49383499999999 | 72.36528 | 3 | 300.03253300684105 | 299.14608152735855 | 1.633291539870591 | 2000 | uniform |
| 10000 | {"batch_max":64,"window_us":100} | 16 | engine_wal | 0 | mode_c | 9.6737 | 13.239905 | 15.940613999999997 | 3 | 1768.3612909870117 | 1766.8265939205266 | 12.572388842416448 | 2000 | uniform |
| 10000 | {"batch_max":256,"window_us":100} | 16 | engine_wal | 0 | mode_c | 9.59285 | 13.238904999999999 | 16.708374999999997 | 3 | 1867.1544120755807 | 1814.0782083583108 | 272.3319244626185 | 2000 | uniform |
| 10000 | {"batch_max":1024,"window_us":1000} | 16 | engine_wal | 0 | mode_c | 0.18385 | 3.620095 | 5.047801 | 3 | 18572.85788055484 | 18157.157460685215 | 809.2678698555139 | 2000 | uniform |
| 10000 | - | 64 | sqlite_fallback | 0 | mode_a | 834.3649 | 900.6129549999999 | 1376.1333049999998 | 3 | 76.22770916696801 | 72.07427429827666 | 6.117431971654738 | 2000 | uniform |
| 10000 | - | 64 | engine_wal | 0 | mode_b | 43.33505 | 55.51348 | 63.393401 | 3 | 1491.0815518492382 | 1454.7354694475002 | 55.24430533774197 | 2000 | uniform |
| 10000 | {"batch_max":1,"window_us":0} | 64 | engine_wal | 0 | mode_c | 208.76435 | 228.31213 | 233.22532 | 3 | 303.31241407846113 | 303.3792397191867 | 0.5728787645761425 | 2000 | uniform |
| 10000 | {"batch_max":64,"window_us":100} | 64 | engine_wal | 0 | mode_c | 32.92744999999999 | 41.31058 | 56.48470699999999 | 3 | 1882.717296249738 | 1885.857707887053 | 17.66757254927347 | 2000 | uniform |
| 10000 | {"batch_max":256,"window_us":100} | 64 | engine_wal | 0 | mode_c | 36.1916 | 51.891085 | 55.657652 | 3 | 1718.1892240050317 | 1711.1066736411374 | 63.847741772660584 | 2000 | uniform |
| 10000 | {"batch_max":1024,"window_us":1000} | 64 | engine_wal | 0 | mode_c | 3.96955 | 4.489504999999999 | 4.632605 | 3 | 19148.108482222706 | 20006.56215238598 | 1411.3716385817631 | 2000 | uniform |
| 10000 | - | 128 | sqlite_fallback | 0 | mode_a | 835.02995 | 1057.797835 | 1143.9980050000001 | 3 | 130.91139536055547 | 144.1841468016658 | 21.53181134003208 | 2000 | uniform |
| 10000 | - | 128 | engine_wal | 0 | mode_b | 23.22905 | 43.72646 | 48.393054 | 3 | 5214.755001081762 | 5109.25764274691 | 426.24771246993214 | 2000 | uniform |
| 10000 | {"batch_max":1,"window_us":0} | 128 | engine_wal | 0 | mode_c | 141.79514999999998 | 165.5882 | 174.143956 | 3 | 880.5354767012972 | 879.3215963538403 | 2.641146622261165 | 2000 | uniform |
| 10000 | {"batch_max":64,"window_us":100} | 128 | engine_wal | 0 | mode_c | 46.36125 | 58.544525 | 66.14514199999999 | 3 | 3727.6705407146887 | 2681.60319647101 | 1499.0504344583906 | 2000 | uniform |
| 10000 | {"batch_max":256,"window_us":100} | 128 | engine_wal | 0 | mode_c | 25.4565 | 36.77728 | 38.190581 | 3 | 4650.832711108309 | 4681.297281102539 | 406.83335075450765 | 2000 | uniform |
| 10000 | {"batch_max":1024,"window_us":1000} | 128 | engine_wal | 0 | mode_c | 4.5385 | 11.05564 | 11.116804 | 3 | 23504.935344704663 | 22805.719218265556 | 1473.0870812862026 | 2000 | uniform |

### Zipfian-style skew (80% top-5 concentration)

Workload 2 is a documented skewed selector (80% of transfers hit the top 5 accounts), not a power-law Zipf distribution.

| accounts | batch_config | concurrency | db_backend_label | errors | mode | p50_ms | p95_ms | p99_ms | runs | tps_mean | tps_median | tps_stdev | transfers | workload |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| 10000 | - | 16 | sqlite_fallback | 0 | mode_a | 81.00444999999999 | 115.30893999999999 | 293.29021199999994 | 3 | 148.35187914975089 | 148.92911366617705 | 1.6905711551098497 | 2000 | zipfian_skew |
| 10000 | - | 16 | engine_wal | 0 | mode_b | 2.1967499999999998 | 3.4172499999999997 | 4.236947 | 3 | 7159.407636135961 | 7439.568386000518 | 454.34909833035874 | 2000 | zipfian_skew |
| 10000 | {"batch_max":1,"window_us":0} | 16 | engine_wal | 0 | mode_c | 16.854300000000002 | 27.876749999999948 | 40.887846 | 3 | 874.1146566066662 | 876.1681347374862 | 14.71954196245082 | 2000 | zipfian_skew |
| 10000 | {"batch_max":64,"window_us":100} | 16 | engine_wal | 0 | mode_c | 2.2916 | 6.924255 | 10.418625 | 3 | 5764.963111789501 | 5715.092358750064 | 566.789207920297 | 2000 | zipfian_skew |
| 10000 | {"batch_max":256,"window_us":100} | 16 | engine_wal | 0 | mode_c | 2.2967 | 6.707624999999998 | 13.471105 | 3 | 5446.920599951384 | 5488.081122619922 | 1151.2463533901675 | 2000 | zipfian_skew |
| 10000 | {"batch_max":1024,"window_us":1000} | 16 | engine_wal | 0 | mode_c | 0.1464 | 1.318265 | 1.446888 | 3 | 46979.188715368975 | 50547.17314934162 | 5170.300944970819 | 2000 | zipfian_skew |
| 10000 | - | 64 | sqlite_fallback | 0 | mode_a | 353.7354 | 428.29090499999995 | 508.0458070000001 | 3 | 167.78871247445775 | 167.95751252706907 | 0.6325476970860177 | 2000 | zipfian_skew |
| 10000 | - | 64 | engine_wal | 0 | mode_b | 8.90795 | 13.28947 | 15.565057999999997 | 3 | 6430.829973880404 | 6625.7965449783915 | 303.09695661487723 | 2000 | zipfian_skew |
| 10000 | {"batch_max":1,"window_us":0} | 64 | engine_wal | 0 | mode_c | 198.5682 | 217.51334999999997 | 249.73002 | 3 | 356.98037888504774 | 324.2394804918317 | 68.29569532133144 | 2000 | zipfian_skew |
| 10000 | {"batch_max":64,"window_us":100} | 64 | engine_wal | 0 | mode_c | 30.03125 | 43.238085 | 47.962834 | 3 | 2070.2156143070847 | 2082.463037322319 | 34.08310883887495 | 2000 | zipfian_skew |
| 10000 | {"batch_max":256,"window_us":100} | 64 | engine_wal | 0 | mode_c | 30.860899999999997 | 38.232854999999994 | 43.844062 | 3 | 2037.549704675961 | 2043.4786873346825 | 15.647158690178069 | 2000 | zipfian_skew |
| 10000 | {"batch_max":1024,"window_us":1000} | 64 | engine_wal | 0 | mode_c | 3.7036999999999995 | 4.35784 | 7.456515 | 3 | 25182.57763741503 | 26497.892755078654 | 1902.9164072664487 | 2000 | zipfian_skew |
| 10000 | - | 128 | sqlite_fallback | 0 | mode_a | 1189.1384 | 1594.4893049999998 | 1623.85465 | 3 | 113.74597135709043 | 105.09857408087659 | 15.042236124162033 | 2000 | zipfian_skew |
| 10000 | - | 128 | engine_wal | 0 | mode_b | 42.9826 | 54.191520000000004 | 56.70429 | 3 | 2986.6734610444296 | 2900.0179656112973 | 324.5372268957914 | 2000 | zipfian_skew |
| 10000 | {"batch_max":1,"window_us":0} | 128 | engine_wal | 0 | mode_c | 406.6438 | 438.38009999999997 | 451.803063 | 3 | 307.5914727647134 | 312.2549237956691 | 8.332212360126858 | 2000 | zipfian_skew |
| 10000 | {"batch_max":64,"window_us":100} | 128 | engine_wal | 0 | mode_c | 60.359899999999996 | 71.82728999999999 | 78.678046 | 3 | 2041.0708041805292 | 2047.513157063608 | 51.64435402371083 | 2000 | zipfian_skew |
| 10000 | {"batch_max":256,"window_us":100} | 128 | engine_wal | 0 | mode_c | 56.97175 | 71.948605 | 84.613823 | 3 | 2144.779896163778 | 2128.7504458401713 | 27.512574476837102 | 2000 | zipfian_skew |
| 10000 | {"batch_max":1024,"window_us":1000} | 128 | engine_wal | 0 | mode_c | 4.59985 | 8.20514 | 8.57271 | 3 | 24187.191247433457 | 24826.92529702313 | 1019.2343832072233 | 2000 | zipfian_skew |

### Cold WAL crash-replay recovery

- **commit_ms_per_run**: [22974.943,23436.0018,23433.7586]
- **hashes**: ["34b4ebf8515b37363a0846925d230fb06748563e1f160ec079a11d0805b8d3f3","34b4ebf8515b37363a0846925d230fb06748563e1f160ec079a11d0805b8d3f3","34b4ebf8515b37363a0846925d230fb06748563e1f160ec079a11d0805b8d3f3"]
- **replay_ms_per_run**: [365.93219999999997,390.80920000000003,390.1279]
- **replay_tps**: [273274.6667278802,255879.33958565968,256326.19456337267]
- **runs**: 3
- **sha256_match**: true
- **transfers_per_run**: 100000

## Notes

- Every measured number above was produced on this machine by this run; nothing was extrapolated or copied.
- Mode A is the naive SQLite row-locking baseline (`BEGIN IMMEDIATE` per transfer); Modes B/C drive the real ChronosLedger engine + WAL.
- Group-commit batching was verified independently: at `batch_max=64` the writer syncs once per batch (16 syncs per 1,000 frames), not once per frame.
- No cloud credentials were used: local SQLite + in-memory fallbacks throughout.
