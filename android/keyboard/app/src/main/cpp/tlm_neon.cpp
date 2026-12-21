#include <jni.h>
#include <cmath>
#include <cstdint>
#include <cstdlib>
#include <cstring>
#include <vector>

#if defined(__ARM_NEON) || defined(__ARM_NEON__)
#include <arm_neon.h>
#endif

namespace {

inline float dot_f32(const float* a, const float* b, int n) {
#if defined(__ARM_NEON) || defined(__ARM_NEON__)
    float32x4_t s0 = vdupq_n_f32(0.0f);
    float32x4_t s1 = vdupq_n_f32(0.0f);
    int i = 0;
    const int n8 = n & ~7;
    for (; i < n8; i += 8) {
        float32x4_t a0 = vld1q_f32(a + i);
        float32x4_t b0 = vld1q_f32(b + i);
        float32x4_t a1 = vld1q_f32(a + i + 4);
        float32x4_t b1 = vld1q_f32(b + i + 4);
#if defined(__aarch64__)
        s0 = vfmaq_f32(s0, a0, b0);
        s1 = vfmaq_f32(s1, a1, b1);
#else
        s0 = vmlaq_f32(s0, a0, b0);
        s1 = vmlaq_f32(s1, a1, b1);
#endif
    }
    const int n4 = n & ~3;
    for (; i < n4; i += 4) {
        float32x4_t a0 = vld1q_f32(a + i);
        float32x4_t b0 = vld1q_f32(b + i);
#if defined(__aarch64__)
        s0 = vfmaq_f32(s0, a0, b0);
#else
        s0 = vmlaq_f32(s0, a0, b0);
#endif
    }
    float32x4_t s = vaddq_f32(s0, s1);
#if defined(__aarch64__)
    float sum = vaddvq_f32(s);
#else
    float32x2_t r = vadd_f32(vget_low_f32(s), vget_high_f32(s));
    r = vpadd_f32(r, r);
    float sum = vget_lane_f32(r, 0);
#endif
    for (; i < n; ++i) {
        sum += a[i] * b[i];
    }
    return sum;
#else
    float s0 = 0.0f, s1 = 0.0f, s2 = 0.0f, s3 = 0.0f;
    int i = 0;
    const int n4 = n & ~3;
    for (; i < n4; i += 4) {
        s0 += a[i] * b[i];
        s1 += a[i + 1] * b[i + 1];
        s2 += a[i + 2] * b[i + 2];
        s3 += a[i + 3] * b[i + 3];
    }
    float sum = (s0 + s1) + (s2 + s3);
    for (; i < n; ++i) {
        sum += a[i] * b[i];
    }
    return sum;
#endif
}

inline void matvec_f32(const float* w, const float* b, const float* x, float* y, int nOut, int nIn) {
#if defined(__ARM_NEON) || defined(__ARM_NEON__)
    int o = 0;
    const int o4 = nOut & ~3;
    const int n4 = nIn & ~3;
    for (; o < o4; o += 4) {
        const float* w0 = w + static_cast<size_t>(o) * nIn;
        const float* w1 = w0 + nIn;
        const float* w2 = w1 + nIn;
        const float* w3 = w2 + nIn;
        float32x4_t a0 = vdupq_n_f32(0.0f);
        float32x4_t a1 = vdupq_n_f32(0.0f);
        float32x4_t a2 = vdupq_n_f32(0.0f);
        float32x4_t a3 = vdupq_n_f32(0.0f);
        int i = 0;
        for (; i < n4; i += 4) {
            float32x4_t xv = vld1q_f32(x + i);
#if defined(__aarch64__)
            a0 = vfmaq_f32(a0, vld1q_f32(w0 + i), xv);
            a1 = vfmaq_f32(a1, vld1q_f32(w1 + i), xv);
            a2 = vfmaq_f32(a2, vld1q_f32(w2 + i), xv);
            a3 = vfmaq_f32(a3, vld1q_f32(w3 + i), xv);
#else
            a0 = vmlaq_f32(a0, vld1q_f32(w0 + i), xv);
            a1 = vmlaq_f32(a1, vld1q_f32(w1 + i), xv);
            a2 = vmlaq_f32(a2, vld1q_f32(w2 + i), xv);
            a3 = vmlaq_f32(a3, vld1q_f32(w3 + i), xv);
#endif
        }
#if defined(__aarch64__)
        float s0 = b[o] + vaddvq_f32(a0);
        float s1 = b[o + 1] + vaddvq_f32(a1);
        float s2 = b[o + 2] + vaddvq_f32(a2);
        float s3 = b[o + 3] + vaddvq_f32(a3);
#else
        auto hsum = [](float32x4_t v) {
            float32x2_t r = vadd_f32(vget_low_f32(v), vget_high_f32(v));
            r = vpadd_f32(r, r);
            return vget_lane_f32(r, 0);
        };
        float s0 = b[o] + hsum(a0);
        float s1 = b[o + 1] + hsum(a1);
        float s2 = b[o + 2] + hsum(a2);
        float s3 = b[o + 3] + hsum(a3);
#endif
        for (; i < nIn; ++i) {
            const float xi = x[i];
            s0 += w0[i] * xi;
            s1 += w1[i] * xi;
            s2 += w2[i] * xi;
            s3 += w3[i] * xi;
        }
        y[o] = s0;
        y[o + 1] = s1;
        y[o + 2] = s2;
        y[o + 3] = s3;
    }
    for (; o < nOut; ++o) {
        y[o] = b[o] + dot_f32(w + static_cast<size_t>(o) * nIn, x, nIn);
    }
#else
    for (int o = 0; o < nOut; ++o) {
        y[o] = b[o] + dot_f32(w + static_cast<size_t>(o) * nIn, x, nIn);
    }
#endif
}

}  // namespace

extern "C" {

JNIEXPORT jlong JNICALL
Java_np_com_nepalikeyboard_tlm_TlmNative_allocFloats(JNIEnv* env, jclass, jfloatArray arr) {
    const jsize n = env->GetArrayLength(arr);
    void* ptr = nullptr;
    const size_t bytes = static_cast<size_t>(n > 0 ? n : 1) * sizeof(float);
    if (posix_memalign(&ptr, 32, bytes) != 0 || ptr == nullptr) {
        return 0;
    }
    if (n > 0) {
        env->GetFloatArrayRegion(arr, 0, n, static_cast<jfloat*>(ptr));
    }
    return reinterpret_cast<jlong>(ptr);
}

JNIEXPORT void JNICALL
Java_np_com_nepalikeyboard_tlm_TlmNative_mv(
    JNIEnv* env, jclass, jlong wPtr, jlong bPtr,
    jfloatArray xArr, jint xo, jfloatArray yArr, jint yo, jint nOut, jint nIn
) {
    const float* w = reinterpret_cast<const float*>(wPtr);
    const float* b = reinterpret_cast<const float*>(bPtr);
    float xStack[2048];
    float yStack[2048];
    std::vector<float> xHeap, yHeap;
    float* x = xStack;
    float* y = yStack;
    if (nIn > 2048) { xHeap.resize(nIn); x = xHeap.data(); }
    if (nOut > 2048) { yHeap.resize(nOut); y = yHeap.data(); }
    env->GetFloatArrayRegion(xArr, xo, nIn, x);
    matvec_f32(w, b, x, y, nOut, nIn);
    env->SetFloatArrayRegion(yArr, yo, nOut, y);
}

JNIEXPORT void JNICALL
Java_np_com_nepalikeyboard_tlm_TlmNative_lnorm(
    JNIEnv* env, jclass, jlong gPtr, jlong bPtr,
    jfloatArray xArr, jint xo, jfloatArray yArr, jint yo, jint n
) {
    const float* g = reinterpret_cast<const float*>(gPtr);
    const float* b = reinterpret_cast<const float*>(bPtr);
    float xStack[1024];
    float yStack[1024];
    std::vector<float> xHeap, yHeap;
    float* x = xStack;
    float* y = yStack;
    if (n > 1024) { xHeap.resize(n); x = xHeap.data(); yHeap.resize(n); y = yHeap.data(); }
    env->GetFloatArrayRegion(xArr, xo, n, x);

    float mu = 0.0f;
    for (int i = 0; i < n; ++i) mu += x[i];
    mu /= static_cast<float>(n);

    float var = 0.0f;
    for (int i = 0; i < n; ++i) {
        const float d = x[i] - mu;
        var += d * d;
    }
    const float inv = 1.0f / std::sqrt(var / static_cast<float>(n) + 1e-5f);
    for (int i = 0; i < n; ++i) {
        y[i] = (x[i] - mu) * inv * g[i] + b[i];
    }
    env->SetFloatArrayRegion(yArr, yo, n, y);
}

JNIEXPORT void JNICALL
Java_np_com_nepalikeyboard_tlm_TlmNative_attend(
    JNIEnv* env, jclass,
    jfloatArray qArr, jint qo, jfloatArray kArr, jfloatArray vArr, jint n,
    jfloatArray outArr, jint oo, jint heads, jint d, jfloatArray scArr, jbooleanArray skipArr
) {
    const int kdLen = n * d;
    float qStack[1024], outStack[1024], scStack[256];
    uint8_t skipStack[256];
    float kvStack[16384];
    std::vector<float> qHeap, outHeap, scHeap, kHeap, vHeap;
    std::vector<uint8_t> skipHeap;

    float* q = (d <= 1024) ? qStack : (qHeap.resize(d), qHeap.data());
    float* out = (d <= 1024) ? outStack : (outHeap.resize(d), outHeap.data());
    float* sc = (n <= 256) ? scStack : (scHeap.resize(n), scHeap.data());

    float* k = nullptr;
    float* v = nullptr;
    if (kdLen <= 8192) {
        k = kvStack;
        v = kvStack + 8192;
    } else {
        kHeap.resize(kdLen);
        vHeap.resize(kdLen);
        k = kHeap.data();
        v = vHeap.data();
    }

    env->GetFloatArrayRegion(qArr, qo, d, q);
    env->GetFloatArrayRegion(kArr, 0, kdLen, k);
    env->GetFloatArrayRegion(vArr, 0, kdLen, v);

    uint8_t* skip = nullptr;
    if (skipArr != nullptr) {
        skip = (n <= 256) ? skipStack : (skipHeap.resize(n), skipHeap.data());
        env->GetBooleanArrayRegion(skipArr, 0, n, skip);
    }

    const int dk = d / heads;
    const float scale = 1.0f / std::sqrt(static_cast<float>(dk));
    for (int h = 0; h < heads; ++h) {
        const int ho = h * dk;
        float mx = -3.4e38f;
        for (int j = 0; j < n; ++j) {
            if (skip != nullptr && skip[j]) {
                sc[j] = -3.4e38f;
                continue;
            }
            const float s = dot_f32(q + ho, k + j * d + ho, dk) * scale;
            sc[j] = s;
            if (s > mx) mx = s;
        }
        float z = 0.0f;
        for (int j = 0; j < n; ++j) {
            if (skip != nullptr && skip[j]) {
                sc[j] = 0.0f;
                continue;
            }
            const float e = std::exp(sc[j] - mx);
            sc[j] = e;
            z += e;
        }
        const float inv = 1.0f / z;
        float* oh = out + ho;
        std::memset(oh, 0, static_cast<size_t>(dk) * sizeof(float));
        for (int j = 0; j < n; ++j) {
            const float p = sc[j];
            if (p == 0.0f) continue;
            const float* vh = v + j * d + ho;
#if defined(__ARM_NEON) || defined(__ARM_NEON__)
            const float32x4_t pv = vdupq_n_f32(p);
            int i = 0;
            const int dk4 = dk & ~3;
            for (; i < dk4; i += 4) {
                float32x4_t ov = vld1q_f32(oh + i);
                float32x4_t vv = vld1q_f32(vh + i);
#if defined(__aarch64__)
                ov = vfmaq_f32(ov, vv, pv);
#else
                ov = vmlaq_f32(ov, vv, pv);
#endif
                vst1q_f32(oh + i, ov);
            }
            for (; i < dk; ++i) {
                oh[i] += p * vh[i];
            }
#else
            for (int i = 0; i < dk; ++i) {
                oh[i] += p * vh[i];
            }
#endif
        }
        for (int i = 0; i < dk; ++i) {
            oh[i] *= inv;
        }
    }
    env->SetFloatArrayRegion(outArr, oo, d, out);
}

}  // extern "C"
