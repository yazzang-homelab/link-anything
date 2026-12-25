#!/usr/bin/python3
"""Stands in for the desktop of a PC: a note to write into, and a log of everything that arrives.

usage: desktop.py <folder>

Fills the screen of $DISPLAY. In the folder it keeps `events.jsonl` (one line for each move, button and
key) and `note.txt` (the text of the note). What is put there as `fill.txt` is added to the note.
"""
import json
import sys
import tkinter as tk
from pathlib import Path

FOLDER = Path(sys.argv[1])
FONT = "DejaVu Sans"
# Drawn into the bar at the bottom. check.mjs looks for exactly these colors.
ICONS = ["#e5484d", "#30a46c", "#3e63dd", "#f5d90a"]
ICON_SIZE, ICON_STEP, BAR = 40, 64, 64

root = tk.Tk()
width, height = root.winfo_screenwidth(), root.winfo_screenheight()
root.overrideredirect(True)
root.geometry(f"{width}x{height}+0+0")
events = open(FOLDER / "events.jsonl", "a", buffering=1, encoding="utf-8")


def log(kind, **details):
    events.write(json.dumps({"kind": kind, **details}, ensure_ascii=False) + "\n")


desk = tk.Canvas(root, width=width, height=height, highlightthickness=0)
desk.pack()
for i in range(48):
    part = i / 47
    shade = "#%02x%02x%02x" % (int(24 + 20 * part), int(52 + 58 * part), int(92 + 40 * part))
    desk.create_rectangle(0, height * i // 48, width, height * (i + 1) // 48 + 1, fill=shade, outline="")


def window(x, y, w, h, title):
    desk.create_rectangle(x + 6, y + 8, x + w + 6, y + h + 8, fill="#14283f", outline="")
    desk.create_rectangle(x, y, x + w, y + h, fill="#ffffff", outline="")
    desk.create_rectangle(x, y, x + w, y + 44, fill="#e8ecf1", outline="")
    desk.create_text(x + 20, y + 22, text=title, anchor="w", font=(FONT, -20, "bold"), fill="#26323f")
    desk.create_text(x + w - 22, y + 22, text="✕", font=(FONT, -20), fill="#5b6875")


note_w = int(width * 0.46)
note_h = int(height * 0.66)
window(60, 60, note_w, note_h, "Note")
note = tk.Text(root, font=(FONT, -28), wrap="word", relief="flat", bg="#ffffff", fg="#1d2733",
               insertwidth=3, highlightthickness=0, padx=20, pady=14)
desk.create_window(60, 104, anchor="nw", width=note_w, height=note_h - 44, window=note)

chart_x = 60 + note_w + 60
chart_w = width - chart_x - 60
window(chart_x, 120, chart_w, note_h, "Visitors this week")
floor = 120 + note_h - 70
for i, value in enumerate([0.42, 0.55, 0.48, 0.71, 0.66, 0.93, 0.80]):
    left = chart_x + 50 + i * (chart_w - 100) / 7
    wide = (chart_w - 100) / 7 - 22
    desk.create_rectangle(left, floor - value * (note_h - 190), left + wide, floor,
                          fill="#3e63dd" if i != 5 else "#30a46c", outline="")
    desk.create_text(left + wide / 2, floor + 26, text="MTWTFSS"[i], font=(FONT, -20), fill="#5b6875")

desk.create_rectangle(0, height - BAR, width, height, fill="#101a26", outline="")
for i, color in enumerate(ICONS):
    left, top = 24 + i * ICON_STEP, height - BAR + (BAR - ICON_SIZE) // 2
    desk.create_rectangle(left, top, left + ICON_SIZE, top + ICON_SIZE, fill=color, outline="")
desk.create_text(width - 24, height - BAR // 2, text="10:24", anchor="e", font=(FONT, -24), fill="#ffffff")


def save(_event):
    (FOLDER / "note.txt").write_text(note.get("1.0", "end-1c"), encoding="utf-8")
    note.edit_modified(False)


def fill():
    more = FOLDER / "fill.txt"
    if more.exists():
        note.insert("end", more.read_text(encoding="utf-8"))
        more.rename(FOLDER / "filled.txt")
    root.after(300, fill)


def pointer(kind):
    return lambda e: log(kind, button=e.num if kind != "move" else 0, x=e.x_root, y=e.y_root)


note.bind("<<Modified>>", save)
root.bind_all("<Motion>", pointer("move"))
root.bind_all("<ButtonPress>", pointer("press"))
root.bind_all("<ButtonRelease>", pointer("release"))
root.bind_all("<KeyPress>", lambda e: log("key", name=e.keysym), add=True)
root.update()
note.focus_force()
save(None)
fill()
log("ready", width=width, height=height)
root.mainloop()
