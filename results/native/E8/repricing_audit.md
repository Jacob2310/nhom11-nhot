# E8 Repricing Audit (`K6.1`, commit `46c578d`)

Formula: `surch = (cAdv / cTrace - 1) * g_atk`, `benignGasUp = (traceWrites * surch) / 60_000_000`

| Source | Scheme | cAdv (ms) | cTrace (ms) | g_atk | traceWrites | Surcharge Key | Surcharge (gas) | Benign Up Key | Benign Gas Up (ratio) |
|---|---|---|---|---|---|---|---|---|---|
| opcode_7750 | MHOT | 84.8715 | 17.7305 | 7750.00 | 1859.22 | surchM | 29347.33 | benignGasUp | 0.909386 |
| opcode_7750 | N-HOT | 41.2070 | 8.0120 | 7750.00 | 1859.22 | surchN | 32109.49 | benignGasUpN | 0.994977 |
| fork_gAtkMeas | MHOT | 84.8715 | 17.7305 | 8451.28 | 1859.22 | surchM | 32002.90 | benignGasUp | 0.991674 |
| fork_gAtkMeas | N-HOT | 41.2070 | 8.0120 | 8451.28 | 1859.22 | surchN | 35015.01 | benignGasUpN | 1.085010 |
