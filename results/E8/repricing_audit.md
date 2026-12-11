# E8 Repricing Audit (`K6.1`)

Formula: `surch = (cAdv / cTrace - 1) * g_atk`, `benignGasUp = (traceWrites * surch) / 60_000_000`

| Scheme | cAdv (ms) | cTrace (ms) | g_atk | traceWrites | Surcharge Key | Surcharge (gas) | Benign Up Key | Benign Gas Up (ratio) |
|---|---|---|---|---|---|---|---|---|
| MHOT | 113.3085 | 19.3035 | 7750.0 | 1859.22 | surchM | 37741.28 | benignGasUp | 1.169489 |
| N-HOT | 67.0895 | 15.2855 | 7750.0 | 1859.22 | surchN | 26265.48 | benignGasUpN | 0.813888 |
