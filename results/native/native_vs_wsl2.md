# Native (`ryzen7-h260-native`) vs WSL2 (`ryzen7-h260-wsl2`) Verification (`commit=46c578d`)

- **`nativeDev` (max relative deviation across Table 2 headline ratios)**: **`0.691306` (`69.13%`)**
- Max per-metric deviation across Table 2 keys (`b*`, `h*`, `c*`): `0.513522` (`51.35%`)
- Recommendation (`K5.3`): **USE NATIVE NUMBERS AS PRIMARY (>10% ratio deviation)**

## Headline Ratios Comparison

| Ratio | WSL2 | Native | Rel Dev |
|---|---:|---:|---:|
| `cPAdv/cPTrace` | 0.6872 | 1.1622 | 69.13% |
| `cNAdv/cNTrace` | 4.1320 | 5.1432 | 24.47% |
| `cMAdv/cMTrace` | 4.2757 | 4.7868 | 11.95% |
| `cMAdv/cNAdv` | 2.0135 | 2.0596 | 2.29% |
| `cPAdv/cNAdv` | 4.1888 | 4.2313 | 1.01% |
| `bPAdv/bPTrace` | 1.0412 | 1.0412 | 0.00% |
| `hPAdv/hPTrace` | 0.9643 | 0.9643 | 0.00% |
| `bMAdv/bMTrace` | 1.8814 | 1.8814 | 0.00% |
| `hMAdv/hMTrace` | 1.5928 | 1.5928 | 0.00% |
| `bNAdv/bNTrace` | 1.6750 | 1.6750 | 0.00% |
| `hNAdv/hNTrace` | 1.4797 | 1.4797 | 0.00% |
| `bMAdv/bNAdv` | 8.6924 | 8.6924 | 0.00% |
| `hMAdv/hNAdv` | 3.9156 | 3.9156 | 0.00% |

## Table 2 Metrics Comparison

| Key | WSL2 | Native | Rel Dev |
|---|---:|---:|---:|
| `cPTrace` | 308.3830 | 150.0215 | 51.35% |
| `cPUni` | 3609.8685 | 1886.7485 | 47.73% |
| `cNTrace` | 12.2435 | 8.0120 | 34.56% |
| `cNUni` | 69.9195 | 45.9720 | 34.25% |
| `cMUni` | 143.1310 | 100.9930 | 29.44% |
| `cMTrace` | 23.8235 | 17.7305 | 25.58% |
| `cNAdv` | 50.5905 | 41.2070 | 18.55% |
| `cPAdv` | 211.9155 | 174.3605 | 17.72% |
| `cMAdv` | 101.8615 | 84.8715 | 16.68% |
| `bPTrace` | 2528.7150 | 2528.7150 | 0.00% |
| `bPUni` | 3349.8060 | 3349.8060 | 0.00% |
| `bPAdv` | 2632.9750 | 2632.9750 | 0.00% |
| `hPTrace` | 7.7645 | 7.7645 | 0.00% |
| `hPUni` | 9.7375 | 9.7375 | 0.00% |
| `hPAdv` | 7.4870 | 7.4870 | 0.00% |
| `bMTrace` | 5074.2270 | 5074.2270 | 0.00% |
| `bMUni` | 7253.8070 | 7253.8070 | 0.00% |
| `bMAdv` | 9546.5680 | 9546.5680 | 0.00% |
| `hMTrace` | 44.2655 | 44.2655 | 0.00% |
| `hMUni` | 60.6785 | 60.6785 | 0.00% |
| `hMAdv` | 70.5050 | 70.5050 | 0.00% |
| `bNTrace` | 655.6875 | 655.6875 | 0.00% |
| `bNUni` | 827.7155 | 827.7155 | 0.00% |
| `bNAdv` | 1098.2650 | 1098.2650 | 0.00% |
| `hNTrace` | 12.1690 | 12.1690 | 0.00% |
| `hNUni` | 15.9090 | 15.9090 | 0.00% |
| `hNAdv` | 18.0060 | 18.0060 | 0.00% |
