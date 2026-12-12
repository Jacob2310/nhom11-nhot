# E8 Repricing Audit (`K6.1`, commit `734c397`)

Formula: `surch = (cAdv / cTrace - 1) * g_atk`, `benignGasUp = (traceWrites * surch) / 60_000_000`

| Source | Scheme | cAdv (ms) | cTrace (ms) | g_atk | traceWrites | Surcharge Key | Surcharge (gas) | Benign Up Key | Benign Gas Up (ratio) |
|---|---|---|---|---|---|---|---|---|---|
| opcode_7750 | MHOT | 100.6630 | 29.2680 | 7750.00 | 1859.22 | surchM | 18904.99 | benignGasUp | 0.585809 |
| opcode_7750 | N-HOT | 53.4695 | 14.4280 | 7750.00 | 1859.22 | surchN | 20971.14 | benignGasUpN | 0.649833 |
| fork_gAtkMeas | MHOT | 100.6630 | 29.2680 | 8451.28 | 1859.22 | surchM | 20615.66 | benignGasUp | 0.638817 |
| fork_gAtkMeas | N-HOT | 53.4695 | 14.4280 | 8451.28 | 1859.22 | surchN | 22868.77 | benignGasUpN | 0.708635 |
