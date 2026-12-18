# E8 Repricing Audit (`K6.1`, commit `5048bc6`)

Formula: `surch = (cAdv / cTrace - 1) * g_atk`, `benignGasUp = (traceWrites * surch) / 60_000_000`

| Source | Scheme | cAdv (ms) | cTrace (ms) | g_atk | traceWrites | Surcharge Key | Surcharge (gas) | Benign Up Key | Benign Gas Up (ratio) |
|---|---|---|---|---|---|---|---|---|---|
| opcode_7750 | MHOT | 101.8615 | 23.8235 | 7750.00 | 1859.22 | surchM | 25386.47 | benignGasUp | 0.786650 |
| opcode_7750 | N-HOT | 50.5905 | 12.2435 | 7750.00 | 1859.22 | surchN | 24273.23 | benignGasUpN | 0.752154 |
| fork_gAtkMeas | MHOT | 101.8615 | 23.8235 | 8451.28 | 1859.22 | surchM | 27683.63 | benignGasUp | 0.857833 |
| fork_gAtkMeas | N-HOT | 50.5905 | 12.2435 | 8451.28 | 1859.22 | surchN | 26469.66 | benignGasUpN | 0.820215 |
