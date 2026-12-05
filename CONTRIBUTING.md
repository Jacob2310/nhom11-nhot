# Quy ước làm việc

## Nhánh

- `main`: luôn build được, chỉ nhận merge qua Pull Request có ít nhất một người khác duyệt.
- Nhánh làm việc đặt tên `<người>/<việc>`, ví dụ:
  - `kiet/k1-env`, `kiet/k3-counters`, `kiet/e4-harness`
  - `duy/nhot-d1-arena`, `duy/nhot-d2-cmr`, `duy/nhot-d3-delta`, `duy/nhot-d4-cache`
  - `linh/e6-trace`, `linh/e3-sampler`
- Không push thẳng lên `main`, không `push --force` lên nhánh người khác.

## Commit

- Một commit một việc, mô tả ngắn bằng tiếng Việt hoặc tiếng Anh: `K3: đếm hoán vị Keccak trong wrapper hash`.
- Không commit `target/`, `vendor/`, `results/raw/`, checkpoint RocksDB hay file > 50 MB.

## Kết quả đo (JSONL)

Mỗi dòng là **một lần đo của một khoá**:

```json
{"key": "cMAdv", "value": 201.4, "commit": "3f2a9c1", "machine": "ryzen7-h260-wsl2", "run": 4, "exp": "E4", "note": "k=32, 10M keys, attack unit"}
```

- `key`: đúng tên trong `experiment_keys.md` của bản thảo (phân biệt hoa thường).
- `value`: đúng đơn vị lưu trữ (tỉ lệ ghi 0.064, không ghi 6.4).
- `commit`: `git rev-parse --short HEAD` của mã đã chạy. Mã phải được commit trước khi đo.
- `machine`: `ryzen7-h260-wsl2` cho mọi số chính; `ryzen7-h260-native` cho lần kiểm chứng native.
- `run`: 1..10. Mỗi cấu hình chạy 10 lần, xen kẽ theo vòng.
- JSONL sinh bằng script trong `tools/analysis/`, không gõ tay.

Các khoá phải bằng nhau (cùng một phép đo, chỉ một người đo, người kia lấy lại số):
`bMAdv = abBaseB = skMThirtytwo`, `hMAdv = abBaseP`, `cMAdv = abBaseC`,
`bNAdv = abCacheB = skNThirtytwo = slBEight`, `hNAdv = abCacheP`, `cNAdv = abCacheC`, `histFull = occF`.

## Máy đo

Mọi số đưa vào bài đo trên máy của Duy. Đặt lịch trước trong nhóm, ghi mỗi phiên đo vào `results/LOG.md`.
