#!/usr/bin/env python3
"""Pack a TransliterationLM seq2seq model for the Rust engine.

    python3 desktop/tools/pack_model.py docs/model/v6_pro desktop/data

Writes s2s.tlmw (int8 weights, see pack_tlm.py for the layout)
and model.meta (vocabulary, shape and hybrid parameters, plain text).
"""
import json
import os
import shutil
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import pack_tlm  # noqa: E402


def main(src, out):
    os.makedirs(out, exist_ok=True)
    n = pack_tlm.pack_seq2seq(f"{src}/encoder.int8.onnx", f"{src}/decoder.int8.onnx", f"{out}/s2s.tlmw")
    cfg = json.load(open(f"{src}/config.json"))
    voc = json.load(open(f"{src}/vocab.json"))
    c = cfg["cfg"]
    lines = [f"d\t{c['d']}", f"h\t{c['h']}", f"enc\t{c['enc']}", f"dec\t{c['dec']}", f"max_src\t{cfg['max_src']}"]
    for k, v in cfg["hybrid"].items():
        lines.append(f"p\t{k}\t{v}")
    for k, v in cfg["suffixes"].items():
        lines.append(f"s\t{k}\t{v}")
    for w in cfg["join"]:
        lines.append(f"j\t{w}")
    for w in cfg["keep"]:
        lines.append(f"k\t{w}")
    for w in (cfg.get("keep_tiers") or {}).get("chat") or []:
        lines.append(f"kc\t{w}")
    for name in ("src", "tgt"):
        lines.append(f"#{name}")
        for t in voc[name]:
            assert "\n" not in t and "\t" not in t
            lines.append(t)
    open(f"{out}/model.meta", "w", encoding="utf-8").write("\n".join(lines) + "\n")
    for f in ("lex_ne.tsv", "direct_ne.tsv"):
        shutil.copy(os.path.join(src, "..", f), os.path.join(out, f))
    print("s2s.tlmw", n, "bytes")


if __name__ == "__main__":
    main(sys.argv[1], sys.argv[2])
