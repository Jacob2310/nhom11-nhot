#!/usr/bin/env python3
"""Total throughput bar chart - total ops / total time"""

import re
import matplotlib.pyplot as plt

def parse_log(filepath):
    """Parse log and extract total time and total ops"""
    total_time = 0
    total_ops = 0
    last_epoch = 0

    # Pattern to match: "   198:  60.693 s >  41,283 writes, ..."
    pattern = r'^\s*(\d+):\s+([\d.]+)\s+s\s+>\s+([\d,]+)\s+writes'

    with open(filepath, 'r') as f:
        for line in f:
            match = re.search(pattern, line)
            if match:
                epoch = int(match.group(1))
                cumulative_time = float(match.group(2))
                writes = int(match.group(3).replace(',', ''))

                if epoch > last_epoch:
                    last_epoch = epoch
                    total_time = cumulative_time
                    total_ops += writes

    return total_time, total_ops, last_epoch

# Parse all logs
results = {}
files = {
    'HOT-Deferred\n(Parallel)': ('hot-deferred-parallel.log', '#4CAF50'),
    'HOT-Deferred\n(Serial)': ('hot-deferred.log', '#2196F3'),
    'RAIN': ('rain.log', '#9C27B0'),
    'LVMT': ('lvmt.log', '#FF5722'),
    'MPT': ('mpt.log', '#607D8B'),
}

print("=" * 70)
print(f"{'Implementation':<25} {'Total Time':>12} {'Total Ops':>15} {'Throughput':>15}")
print("=" * 70)

colors = []
for name, (filepath, color) in files.items():
    try:
        total_time, total_ops, epochs = parse_log(filepath)
        throughput = total_ops / total_time / 1000  # k ops/s
        results[name] = {
            'time': total_time,
            'ops': total_ops,
            'throughput': throughput,
            'epochs': epochs,
            'color': color
        }
        print(f"{name.replace(chr(10), ' '):<25} {total_time:>10.1f}s {total_ops:>15,} {throughput:>12.1f}k ops/s")
    except FileNotFoundError:
        print(f"Warning: {filepath} not found")

print("=" * 70)

# Sort by throughput descending
sorted_names = sorted(results.keys(), key=lambda n: results[n]['throughput'], reverse=True)

# Create bar chart
fig, ax = plt.subplots(figsize=(12, 6))

names = sorted_names
throughputs = [results[n]['throughput'] for n in names]
colors = [results[n]['color'] for n in names]

bars = ax.bar(range(len(names)), throughputs, color=colors, width=0.6, edgecolor='white', linewidth=2)

# Add value labels on bars
for i, (bar, tput) in enumerate(zip(bars, throughputs)):
    height = bar.get_height()
    ax.text(bar.get_x() + bar.get_width()/2, height + 1,
            f'{tput:.1f}k',
            ha='center', va='bottom', fontsize=13, fontweight='bold')

ax.set_ylabel('Total Throughput (k ops/s)', fontsize=13)
ax.set_title('Overall Write Throughput Comparison\n(Total Ops / Total Time, 200 epochs)', fontsize=15, fontweight='bold')
ax.set_ylim(0, max(throughputs) * 1.15)
ax.set_xticks(range(len(names)))
ax.set_xticklabels(names, fontsize=11)
ax.grid(axis='y', alpha=0.3)

# Add detail annotations
for i, name in enumerate(names):
    r = results[name]
    ax.text(i, 3, f'{r["ops"]/1e6:.2f}M ops\n{r["time"]:.1f}s',
            ha='center', va='bottom', fontsize=9, color='white', fontweight='bold')

plt.tight_layout()
plt.savefig('total_throughput.png', dpi=150, bbox_inches='tight')
print("\nSaved: total_throughput.png")

# Also update the throughput over time chart
print("\nGenerating throughput over time chart...")

def parse_log_detailed(filepath):
    """Parse benchmark log file and extract throughput per epoch"""
    epochs = []
    throughputs = []

    pattern = r'^\s*(\d+):\s+[\d.]+\s+s\s+>\s+[\d,]+\s+writes,\s+round:\s+[\d.]+\s+ms/epoch,\s+write_tput:\s+([\d,]+)\s+ops/s'

    with open(filepath, 'r') as f:
        for line in f:
            match = re.search(pattern, line)
            if match:
                epoch = int(match.group(1))
                tput = int(match.group(2).replace(',', ''))
                if epoch > 2:  # Skip warmup
                    epochs.append(epoch)
                    throughputs.append(tput / 1000)  # k ops/s

    return epochs, throughputs

# Parse detailed data
detailed_data = {}
for name, (filepath, color) in files.items():
    try:
        epochs, tputs = parse_log_detailed(filepath)
        detailed_data[name] = (epochs, tputs, color)
    except FileNotFoundError:
        pass

# Create throughput over time chart
plt.figure(figsize=(14, 7))

for name in sorted_names:
    if name in detailed_data:
        epochs, tputs, color = detailed_data[name]
        label = name.replace('\n', ' ')
        plt.plot(epochs, tputs, '-o', label=label, color=color,
                 markersize=4, linewidth=1.8, alpha=0.85)

plt.xlabel('Epoch', fontsize=13)
plt.ylabel('Throughput (k ops/s)', fontsize=13)
plt.title('Write Throughput Over Time: All Implementations', fontsize=15, fontweight='bold')
plt.legend(loc='upper right', fontsize=11)
plt.grid(True, alpha=0.3)
plt.ylim(bottom=0)

# Add reference line
plt.axhline(y=100, color='gray', linestyle='--', alpha=0.5, linewidth=1)
plt.text(5, 103, '100k ops/s', fontsize=10, color='gray')

plt.tight_layout()
plt.savefig('throughput_comparison.png', dpi=150, bbox_inches='tight')
print("Saved: throughput_comparison.png")
