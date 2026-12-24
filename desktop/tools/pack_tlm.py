"""Pack the TinyLM int8 ONNX seq2seq encoder/decoder into a dependency-free weight file (``s2s.tlmw``).

``pack_seq2seq(enc_path, dec_path, out)`` is invoked by ``pack_model.py`` to produce the ``TLW1`` weight
file consumed by the desktop Rust inference engine (``tlm-core``). Weights stay int8 (symmetric,
per-tensor scale) while activations are float32.

File format (little endian):
    magic "TLW1" | u32 n_tensors | repeat { u16 name_len, name utf8, u8 kind, u8 ndim, u32 dims[ndim], payload }
    kind 0: float32 payload
    kind 1: int8 payload, preceded by float32 scale (per tensor)           value = q * scale
Linear weights are stored transposed ([out, in]) so the inner dot-product loop is contiguous.
"""
import array
import struct
import sys
from collections import defaultdict

try:
    import numpy as np
    import onnx
    from onnx import numpy_helper
    _HAS_ONNX = True
except ImportError:
    _HAS_ONNX = False


def _read_varint(buf, pos):
    res = 0
    shift = 0
    while True:
        b = buf[pos]
        pos += 1
        res |= (b & 0x7F) << shift
        if not (b & 0x80):
            return res, pos
        shift += 7


def _skip_field(buf, pos, wire):
    if wire == 0:
        _, pos = _read_varint(buf, pos)
        return pos
    if wire == 1:
        return pos + 8
    if wire == 2:
        ln, pos = _read_varint(buf, pos)
        return pos + ln
    if wire == 5:
        return pos + 4
    raise ValueError(f"unsupported protobuf wire type {wire}")


def _parse_node_proto(buf):
    pos, end = 0, len(buf)
    inputs, outputs, op_type = [], [], ""
    while pos < end:
        tag, pos = _read_varint(buf, pos)
        field, wire = tag >> 3, tag & 7
        if field == 1 and wire == 2:
            ln, pos = _read_varint(buf, pos)
            inputs.append(buf[pos:pos + ln].decode("utf-8"))
            pos += ln
        elif field == 2 and wire == 2:
            ln, pos = _read_varint(buf, pos)
            outputs.append(buf[pos:pos + ln].decode("utf-8"))
            pos += ln
        elif field == 4 and wire == 2:
            ln, pos = _read_varint(buf, pos)
            op_type = buf[pos:pos + ln].decode("utf-8")
            pos += ln
        else:
            pos = _skip_field(buf, pos, wire)
    return _SimpleNode(op_type, inputs, outputs)


class _SimpleNode:
    __slots__ = ("op_type", "input", "output")

    def __init__(self, op_type, inp, out):
        self.op_type = op_type
        self.input = inp
        self.output = out


class _SimpleGraph:
    __slots__ = ("node",)

    def __init__(self, nodes):
        self.node = nodes


class _SimpleModel:
    __slots__ = ("graph",)

    def __init__(self, nodes):
        self.graph = _SimpleGraph(nodes)


class _PureTensor:
    """Minimal tensor representation for pure-Python ONNX packing."""

    __slots__ = ("dims", "dtype", "data")

    def __init__(self, dims, dtype, data):
        self.dims = tuple(dims)
        self.dtype = dtype  # "f32", "i8", "u8", "i32", "i64"
        self.data = data    # array.array

    @property
    def ndim(self):
        return len(self.dims)

    @property
    def shape(self):
        return self.dims

    def as_f32(self):
        if self.dtype == "f32":
            return self
        return _PureTensor(self.dims, "f32", array.array("f", (float(v) for v in self.data)))

    def as_i8(self):
        if self.dtype == "i8":
            return self
        return _PureTensor(self.dims, "i8", array.array("b", (int(v) for v in self.data)))

    def scalar_float(self):
        return float(self.data[0])

    def scalar_int(self):
        return int(self.data[0])

    def transpose_2d(self):
        assert len(self.dims) == 2
        rows, cols = self.dims
        src = self.data
        out = array.array(src.typecode, [0]) * (rows * cols)
        for r in range(rows):
            base = r * cols
            for c in range(cols):
                out[c * rows + r] = src[base + c]
        return _PureTensor((cols, rows), self.dtype, out)

    def to_le_bytes(self):
        a = array.array(self.data.typecode, self.data)
        if sys.byteorder != "little" and a.itemsize > 1:
            a.byteswap()
        return a.tobytes()


def _parse_tensor_proto(buf):
    pos, end = 0, len(buf)
    dims = []
    data_type = 0
    float_data = array.array("f")
    int32_data = array.array("i")
    int64_data = array.array("q")
    raw_data = None
    name = ""
    while pos < end:
        tag, pos = _read_varint(buf, pos)
        field, wire = tag >> 3, tag & 7
        if field == 1:
            if wire == 0:
                v, pos = _read_varint(buf, pos)
                dims.append(v)
            elif wire == 2:
                ln, pos = _read_varint(buf, pos)
                p2 = pos + ln
                while pos < p2:
                    v, pos = _read_varint(buf, pos)
                    dims.append(v)
            else:
                pos = _skip_field(buf, pos, wire)
        elif field == 2 and wire == 0:
            data_type, pos = _read_varint(buf, pos)
        elif field == 4:
            if wire == 5:
                float_data.append(struct.unpack_from("<f", buf, pos)[0])
                pos += 4
            elif wire == 2:
                ln, pos = _read_varint(buf, pos)
                a = array.array("f")
                a.frombytes(buf[pos:pos + ln])
                if sys.byteorder != "little":
                    a.byteswap()
                float_data.extend(a)
                pos += ln
            else:
                pos = _skip_field(buf, pos, wire)
        elif field == 5:
            if wire == 0:
                v, pos = _read_varint(buf, pos)
                if v >= (1 << 63):
                    v -= (1 << 64)
                int32_data.append(v)
            elif wire == 2:
                ln, pos = _read_varint(buf, pos)
                p2 = pos + ln
                while pos < p2:
                    v, pos = _read_varint(buf, pos)
                    if v >= (1 << 63):
                        v -= (1 << 64)
                    int32_data.append(v)
            else:
                pos = _skip_field(buf, pos, wire)
        elif field == 7:
            if wire == 0:
                v, pos = _read_varint(buf, pos)
                if v >= (1 << 63):
                    v -= (1 << 64)
                int64_data.append(v)
            elif wire == 2:
                ln, pos = _read_varint(buf, pos)
                p2 = pos + ln
                while pos < p2:
                    v, pos = _read_varint(buf, pos)
                    if v >= (1 << 63):
                        v -= (1 << 64)
                    int64_data.append(v)
            else:
                pos = _skip_field(buf, pos, wire)
        elif field == 8 and wire == 2:
            ln, pos = _read_varint(buf, pos)
            name = buf[pos:pos + ln].decode("utf-8")
            pos += ln
        elif field == 9 and wire == 2:
            ln, pos = _read_varint(buf, pos)
            raw_data = buf[pos:pos + ln]
            pos += ln
        else:
            pos = _skip_field(buf, pos, wire)

    # ONNX TensorProto.DataType: 1=FLOAT, 2=UINT8, 3=INT8, 6=INT32, 7=INT64
    type_map = {1: ("f32", "f"), 2: ("u8", "B"), 3: ("i8", "b"), 6: ("i32", "i"), 7: ("i64", "q")}
    dtype, tc = type_map.get(data_type, ("f32", "f"))
    if raw_data is not None:
        a = array.array(tc)
        a.frombytes(raw_data)
        if sys.byteorder != "little" and a.itemsize > 1:
            a.byteswap()
        return name, _PureTensor(dims, dtype, a)
    if data_type == 1:
        return name, _PureTensor(dims, "f32", float_data)
    if data_type == 7:
        return name, _PureTensor(dims, "i64", int64_data)
    if data_type == 3:
        return name, _PureTensor(dims, "i8", array.array("b", (v - 256 if v > 127 else v for v in int32_data)))
    if data_type == 2:
        return name, _PureTensor(dims, "u8", array.array("B", (v & 0xFF for v in int32_data)))
    return name, _PureTensor(dims, "i32", int32_data)


def _load_onnx_pure(path):
    buf = open(path, "rb").read()
    pos, end = 0, len(buf)
    graph_buf = None
    while pos < end:
        tag, pos = _read_varint(buf, pos)
        field, wire = tag >> 3, tag & 7
        if field == 7 and wire == 2:
            ln, pos = _read_varint(buf, pos)
            graph_buf = buf[pos:pos + ln]
            pos += ln
        else:
            pos = _skip_field(buf, pos, wire)
    assert graph_buf is not None, f"no graph in {path}"
    nodes = []
    init = {}
    pos, end = 0, len(graph_buf)
    while pos < end:
        tag, pos = _read_varint(graph_buf, pos)
        field, wire = tag >> 3, tag & 7
        if field == 1 and wire == 2:
            ln, pos = _read_varint(graph_buf, pos)
            nodes.append(_parse_node_proto(graph_buf[pos:pos + ln]))
            pos += ln
        elif field == 5 and wire == 2:
            ln, pos = _read_varint(graph_buf, pos)
            name, tensor = _parse_tensor_proto(graph_buf[pos:pos + ln])
            init[name] = tensor
            pos += ln
        else:
            pos = _skip_field(graph_buf, pos, wire)
    return _SimpleModel(nodes), init


def load(path):
    if _HAS_ONNX:
        m = onnx.load(path)
        init = {i.name: numpy_helper.to_array(i) for i in m.graph.initializer}
        return m, init
    return _load_onnx_pure(path)


def deq(init, base):
    """Dequantize `<base>_quantized` with `<base>_scale/_zero_point`, or return `<base>` if already float32."""
    if base in init and (base + "_quantized") not in init:
        if _HAS_ONNX:
            return init[base].astype(np.float32)
        return init[base].as_f32()
    if _HAS_ONNX:
        q = init[base + "_quantized"].astype(np.float32)
        zp = init[base + "_zero_point"].astype(np.float32)
        return (q - zp) * init[base + "_scale"].astype(np.float32)
    q = init[base + "_quantized"]
    zp = init[base + "_zero_point"].scalar_float()
    sc = init[base + "_scale"].scalar_float()
    return _PureTensor(q.dims, "f32", array.array("f", ((float(v) - zp) * sc for v in q.data)))


def linear_weights(m, init):
    """MatMulInteger weight -> (bias name, int8 [out,in], scale)."""
    cons = defaultdict(list)
    for n in m.graph.node:
        for i in n.input:
            cons[i].append(n)
    out = {}
    for n in m.graph.node:
        if n.op_type == "MatMulInteger":
            wname = n.input[1]
            base = wname[: -len("_quantized")]
            zp_t = init[base + "_zero_point"]
            zp_val = int(zp_t) if _HAS_ONNX else zp_t.scalar_int()
            assert zp_val == 0, "expected symmetric int8 weights"
            if _HAS_ONNX:
                W = np.ascontiguousarray(init[wname].astype(np.int8).T)
                scale = float(init[base + "_scale"])
            else:
                W = init[wname].as_i8().transpose_2d()
                scale = init[base + "_scale"].scalar_float()
        elif n.op_type == "MatMul" and len(n.input) >= 2 and n.input[1] in init:
            wname = n.input[1]
            raw_w = init[wname]
            if _HAS_ONNX:
                wf = np.ascontiguousarray(raw_w.astype(np.float32).T)
                mx = float(np.abs(wf).max()) if wf.size else 0.0
                scale = (mx / 127.0) if mx > 0.0 else 1.0
                W = np.clip(np.round(wf / scale), -127, 127).astype(np.int8)
            else:
                wf = raw_w.as_f32().transpose_2d()
                mx = max((abs(v) for v in wf.data), default=0.0)
                scale = (mx / 127.0) if mx > 0.0 else 1.0
                inv = 1.0 / scale
                W = _PureTensor(
                    wf.dims,
                    "i8",
                    array.array("b", (max(-127, min(127, int(round(v * inv)))) for v in wf.data)),
                )
        else:
            continue
        frontier, bias = [n.output[0]], None
        for _ in range(6):
            nxt = []
            for t in frontier:
                for c in cons[t]:
                    if c.op_type == "Add" and any(i in init and i.endswith(("bias", "out_bias")) for i in c.input):
                        bias = [i for i in c.input if i in init][0]
                    elif c.op_type in ("Cast", "Mul"):
                        nxt.append(c.output[0])
            if bias:
                break
            frontier = nxt
        if n.op_type == "MatMul" and not bias:
            continue
        assert bias, f"no bias found for {wname}"
        out[bias] = (W, scale)
    return out


class Writer:
    def __init__(self):
        self.items = []

    def f32(self, name, a):
        if _HAS_ONNX:
            self.items.append((name, 0, np.asarray(a, dtype=np.float32), None))
        else:
            self.items.append((name, 0, a.as_f32(), None))

    def i8(self, name, q, scale):
        if _HAS_ONNX:
            self.items.append((name, 1, np.asarray(q, dtype=np.int8), np.float32(scale)))
        else:
            self.items.append((name, 1, q.as_i8(), float(scale)))

    def save(self, path):
        b = bytearray(b"TLW1" + struct.pack("<I", len(self.items)))
        for name, kind, a, sc in self.items:
            nm = name.encode()
            b += struct.pack("<H", len(nm)) + nm + struct.pack("<BB", kind, a.ndim) + struct.pack(f"<{a.ndim}I", *a.shape)
            if kind == 1:
                b += struct.pack("<f", float(sc))
            if _HAS_ONNX:
                b += a.astype({0: "<f4", 1: "i1"}[kind]).tobytes()
            else:
                b += a.to_le_bytes()
        open(path, "wb").write(bytes(b))
        return len(b)


def _is_f32(v):
    return (v.dtype == np.float32) if _HAS_ONNX else (v.dtype == "f32")


def pack_seq2seq(enc_path, dec_path, out):
    w = Writer()
    for tag, p in (("enc", enc_path), ("dec", dec_path)):
        m, init = load(p)
        lin = linear_weights(m, init)
        for bias, (W, s) in lin.items():
            nm = bias[2:] if bias.startswith("m.") else bias
            nm = nm[: -len(".bias")] if nm.endswith(".bias") else "out"
            w.i8(nm + ".weight", W, s)
            w.f32(nm + ".bias", init[bias])
        for k, v in init.items():
            if k.startswith("m.") and _is_f32(v) and (".n" in k or k.startswith(("m.ne.", "m.nd."))) and "bias" not in k.split(".")[-2:-1]:
                w.f32(k[2:], v)
        for e in ("se", "sp") if tag == "enc" else ("te", "tp"):
            w.f32(e + ".weight", deq(init, f"m.{e}.weight"))
        if tag == "dec":
            w.f32("out_bias", init["m.out_bias"])
        # layer norms (weights + biases) – collected explicitly so nothing is missed
        for k, v in init.items():
            if k.startswith("m.") and _is_f32(v) and v.ndim == 1:
                nm = k[2:]
                parts = nm.split(".")
                if len(parts) >= 2 and (parts[-2] in ("n1", "n2", "n3", "ne", "nd", "ln1", "ln2", "ln") or parts[0] in ("ne", "nd")):
                    if not any(it[0] == nm for it in w.items):
                        w.f32(nm, v)
    return w.save(out)
