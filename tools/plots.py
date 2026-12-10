"""Draws the README charts from results/*.json.

    python tools/plots.py
"""

from __future__ import annotations

import json
import os

import matplotlib

matplotlib.use("Agg")
import matplotlib.pyplot as plt  # noqa: E402

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
RES = os.path.join(ROOT, "results")
DOCS = os.path.join(ROOT, "docs")

BLUE = "#257de0"
TEXT = "#191919"
MUTED = "#666666"
GRID = "#e5e5e5"


def style(ax):
    for s in ("top", "right"):
        ax.spines[s].set_visible(False)
    for s in ("left", "bottom"):
        ax.spines[s].set_color(GRID)
    ax.tick_params(colors=MUTED, labelsize=9)
    ax.xaxis.label.set_color(MUTED)
    ax.yaxis.label.set_color(MUTED)
    ax.title.set_color(TEXT)


def ladder():
    path = os.path.join(RES, "ladder.json")
    if not os.path.exists(path):
        return
    data = json.load(open(path))
    steps = data["steps"]
    labels = [s["label"] for s in steps]
    elo = [s["elo"] for s in steps]
    lo = [s["elo"] - s["elo_lo"] for s in steps]
    hi = [s["elo_hi"] - s["elo"] for s in steps]
    fig, ax = plt.subplots(figsize=(8, 0.42 * len(steps) + 1.2), dpi=150)
    y = list(range(len(steps)))[::-1]
    ax.barh(y, elo, height=0.55, color=BLUE)
    ax.errorbar(elo, y, xerr=[lo, hi], fmt="none", ecolor=MUTED, elinewidth=1, capsize=3)
    for yi, e, h in zip(y, elo, hi):
        ax.text(e + h + 8 if e >= 0 else 8, yi, f"{e:+.0f}", va="center", fontsize=9, color=TEXT)
    ax.set_yticks(y)
    ax.set_yticklabels(labels, fontsize=9, color=TEXT)
    ax.axvline(0, color=MUTED, linewidth=0.8)
    ax.set_xlabel(f"Elo gained over the previous step (95% CI, {data['games_per_step']} games, {data['tc']}s)")
    total = sum(elo)
    ax.set_title(f"What each idea is worth: about {total:+.0f} Elo in total", loc="left", fontsize=11)
    ax.grid(axis="x", color=GRID, linewidth=0.6)
    ax.set_axisbelow(True)
    style(ax)
    fig.tight_layout()
    fig.savefig(os.path.join(DOCS, "ladder.png"))


def calibration():
    path = os.path.join(RES, "calibration.json")
    if not os.path.exists(path):
        return
    rows = json.load(open(path))["levels"]
    x = [r["level"] for r in rows]
    y = [r["measured"] for r in rows]
    lo = [r["measured"] - r["lo"] for r in rows]
    hi = [r["hi"] - r["measured"] for r in rows]
    fig, ax = plt.subplots(figsize=(6, 4.5), dpi=150)
    span = [min(x + y) - 100, max(x + y) + 100]
    ax.plot(span, span, color=MUTED, linewidth=1, linestyle="--")
    mid = (span[0] + span[1]) / 2 + 150
    ax.text(mid + 40, mid - 60, "perfect calibration", color=MUTED, fontsize=8, ha="left", rotation=0)
    ax.errorbar(x, y, yerr=[lo, hi], fmt="o", color=BLUE, ecolor=MUTED, elinewidth=1, capsize=3, markersize=6)
    ax.set_xlabel("Coach level (nominal Elo)")
    ax.set_ylabel("Measured Elo (95% CI)")
    ax.set_title("Does level 1400 play like a 1400?", loc="left", fontsize=11)
    ax.grid(color=GRID, linewidth=0.6)
    ax.set_axisbelow(True)
    style(ax)
    fig.tight_layout()
    fig.savefig(os.path.join(DOCS, "calibration.png"))


if __name__ == "__main__":
    os.makedirs(DOCS, exist_ok=True)
    ladder()
    calibration()
