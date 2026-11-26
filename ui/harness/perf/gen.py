"""Writes two ~64 KiB Markdown notes (a.md, b.md: same shape, different text) into the directory given."""
import pathlib, random, sys

out_dir = pathlib.Path(sys.argv[1])
random.seed(1)
words = "the meeting decided to ship rollout queue review admin beta design token panel render block list detail search keyboard focus".split()


def para(n):
    return " ".join(random.choice(words) for _ in range(n)).capitalize() + "."


parts, i = [], 0
while sum(len(x) + 2 for x in parts) < 65536:
    i += 1
    parts.append(f"## Section {i}")
    parts.append(para(60) + " Some **bold** and `code` and a [link](https://example.com).")
    parts.append("\n".join(f"- {para(12)}" for _ in range(5)))
    if i % 3 == 0:
        parts.append("```rust\nfn main() {\n    println!(\"hi\");\n}\n```")
    if i % 4 == 0:
        parts.append("| A | B | C |\n|---|---|---|\n" + "\n".join(f"| {para(2)} | {para(3)} | {i} |" for _ in range(4)))
    parts.append("> [12:0%d] **Speaker 1:** %s" % (i % 10, para(20)))
md = "\n\n".join(parts)
(out_dir / "a.md").write_text(md)
(out_dir / "b.md").write_text(md.replace("Section", "Part"))
print(len(md.encode()), "bytes")
