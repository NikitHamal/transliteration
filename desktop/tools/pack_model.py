#!/usr/bin/env python3
"""Pack a TransliterationLM seq2seq model (v8_compact, v8_pro, etc.) for the Rust engine.

    python3 desktop/tools/pack_model.py docs/model/v8_compact desktop/data
    python3 desktop/tools/pack_model.py docs/model/v8_pro desktop/data

Writes s2s.tlmw (int8 weights, see pack_tlm.py for the layout),
model.meta (vocabulary, shape and hybrid parameters, plain text),
and copies lex_ne.tsv, direct_ne.tsv, and optional subword_lm.tsv.
"""
import json
import os
import shutil
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import pack_tlm  # noqa: E402


def _load_config_and_weights_dir(src):
    src_abs = os.path.abspath(src)
    with open(os.path.join(src_abs, "config.json"), encoding="utf-8") as f:
        cfg = json.load(f)
    weights_dir = src
    if "base_model" in cfg and not os.path.isfile(os.path.join(src_abs, "encoder.int8.onnx")):
        base_dir = os.path.join(os.path.dirname(src_abs), cfg["base_model"])
        with open(os.path.join(base_dir, "config.json"), encoding="utf-8") as f:
            base_cfg = json.load(f)
        merged_hybrid = dict(base_cfg.get("hybrid", {}))
        merged_hybrid.update(cfg.get("hybrid", {}))
        merged = dict(base_cfg)
        merged.update(cfg)
        merged["hybrid"] = merged_hybrid
        cfg = merged
        weights_dir = base_dir
    parent_cfg_path = os.path.join(os.path.dirname(src_abs), "config.json")
    if os.path.isfile(parent_cfg_path):
        with open(parent_cfg_path, encoding="utf-8") as f:
            parent_cfg = json.load(f)
        if isinstance(parent_cfg.get("keep"), list):
            cfg["keep"] = parent_cfg["keep"]
        if isinstance(parent_cfg.get("keep_tiers"), dict):
            merged_tiers = dict(cfg.get("keep_tiers") or {})
            merged_tiers.update(parent_cfg["keep_tiers"])
            cfg["keep_tiers"] = merged_tiers
    return cfg, weights_dir


def main(src, out):
    os.makedirs(out, exist_ok=True)
    cfg, weights_dir = _load_config_and_weights_dir(src)
    n = pack_tlm.pack_seq2seq(
        os.path.join(weights_dir, "encoder.int8.onnx"),
        os.path.join(weights_dir, "decoder.int8.onnx"),
        os.path.join(out, "s2s.tlmw"),
    )
    voc = json.load(open(os.path.join(weights_dir, "vocab.json"), encoding="utf-8"))
    c = cfg["cfg"]
    lines = [
        f"model\t{cfg.get('model_name', os.path.basename(os.path.abspath(src)))}",
        f"d\t{c['d']}",
        f"h\t{c['h']}",
        f"enc\t{c['enc']}",
        f"dec\t{c['dec']}",
        f"max_src\t{cfg['max_src']}",
    ]
    for k, v in cfg["hybrid"].items():
        if isinstance(v, bool):
            v = 1 if v else 0
        lines.append(f"p\t{k}\t{v}")
    suffixes = cfg["suffixes"]
    for k, v in (suffixes.items() if isinstance(suffixes, dict) else suffixes):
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
    open(os.path.join(out, "model.meta"), "w", encoding="utf-8").write("\n".join(lines) + "\n")
    parent = os.path.join(src, "..")
    for f in ("lex_ne.tsv", "direct_ne.tsv"):
        shutil.copy(os.path.join(parent, f), os.path.join(out, f))
    lm_src = os.path.join(parent, cfg.get("lm_file", "subword_lm.tsv"))
    lm_dst = os.path.join(out, "subword_lm.tsv")
    if os.path.isfile(lm_src):
        shutil.copy(lm_src, lm_dst)
    elif not os.path.isfile(lm_dst):
        open(lm_dst, "w", encoding="utf-8").write("")
    ft_name = (cfg.get("hybrid") or {}).get("freq_tab") or "freq_ne.bin"
    ft_src = os.path.join(parent, ft_name)
    ft_dst = os.path.join(out, "freq_ne.bin")
    if os.path.isfile(ft_src):
        shutil.copy(ft_src, ft_dst)
    elif not os.path.isfile(ft_dst):
        open(ft_dst, "wb").write(b"")
    print(f"packed {cfg.get('model_name', 'model')}: s2s.tlmw {n} bytes")


if __name__ == "__main__":
    main(sys.argv[1], sys.argv[2])
