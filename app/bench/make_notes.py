"""Writes the timing notes for ticket 01 into a folder (default $TMPDIR/nevis-bench):

- note-1mb.md: about 1 MB of mixed English and Persian Markdown (headings, **bold**, lists,
  long wrapping paragraphs, Persian digits), in paragraphs of a few hundred characters.
- note-10k.md: exactly 10,000 lines of the same mix, mostly short.
- small.md: a few lines, for cold start.

Made up from word lists (seeded, so every run gets the same notes): no real notes.
Usage: python3 -I make_notes.py [folder]
"""
import os
import random
import sys

EN = ("the a note editor wraps every paragraph to the window and keeps its caret where the "
      "reader expects it while typing fast in a long document with headings lists and bold "
      "words mixed through it so layout cost shows up quickly").split()
FA = ("این یک یادداشت است که ویرایشگر آن را در پنجره می‌پیچد و نشانگر را همان جایی نگه می‌دارد "
      "که خواننده انتظار دارد وقتی تند در یک سند بلند با سرفصل‌ها و فهرست‌ها و واژه‌های پررنگ "
      "می‌نویسد").split()
DIGITS = ["۱۴۰۳", "۲۵", "۷", "۱۲۰", "2026", "42"]


def words(rng, n, persian):
    pool = FA if persian else EN
    out = []
    for _ in range(n):
        w = rng.choice(pool)
        r = rng.random()
        if r < 0.06:
            w = f"**{w} {rng.choice(pool)}**"
        elif r < 0.09:
            w = rng.choice(DIGITS)
        elif r < 0.12:
            w = rng.choice(EN if persian else FA)  # the other script, mid-sentence
        out.append(w)
    return " ".join(out)


def block(rng, long):
    persian = rng.random() < 0.45
    r = rng.random()
    if r < 0.08:
        return "#" * rng.randint(1, 3) + " " + words(rng, rng.randint(2, 6), persian)
    if r < 0.2:
        return "- " + words(rng, rng.randint(4, 14), persian)
    if r < 0.25:
        return ""
    n = rng.randint(30, 110) if long else rng.randint(3, 22)
    return words(rng, n, persian)


def main():
    folder = sys.argv[1] if len(sys.argv) > 1 else os.path.join(os.environ.get("TMPDIR", "/tmp"), "nevis-bench")
    os.makedirs(folder, exist_ok=True)
    rng = random.Random(1)
    lines, size = [], 0
    while size < 1_000_000:
        line = block(rng, long=True)
        lines.append(line)
        size += len(line.encode()) + 1
    with open(os.path.join(folder, "note-1mb.md"), "w", encoding="utf-8") as f:
        f.write("\n".join(lines) + "\n")
    rng = random.Random(2)
    with open(os.path.join(folder, "note-10k.md"), "w", encoding="utf-8") as f:
        f.write("\n".join(block(rng, long=False) for _ in range(10_000)) + "\n")
    with open(os.path.join(folder, "small.md"), "w", encoding="utf-8") as f:
        f.write("# سلام nevis\n\nA **small** note. یک یادداشت **کوچک** با ۱۲ واژه.\n")
    print(folder)


if __name__ == "__main__":
    main()
