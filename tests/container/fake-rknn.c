/* A stand-in for Rockchip's librknnrt.so, for tests on machines without an NPU. It is never shipped.
 * It takes the same calls, but the ".rknn" files hold the ONNX models that the real ones were converted from,
 * and onnxruntime computes them. So it shows whether NuvoraOS uses the interface correctly. It says nothing about the
 * real NPU's speed or results.
 *   gcc -shared -fPIC -o librknnrt.so fake-rknn.c -I DIR_WITH_onnxruntime_c_api.h -L DIR -l:libonnxruntime.so */
#include <onnxruntime_c_api.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

typedef struct { uint32_t index, n_dims, dims[16]; char name[256]; uint32_t n_elems, size; int fmt, type, qnt; int8_t fl; int32_t zp; float scale; uint32_t w_stride, size_with_stride; uint8_t pass_through; uint32_t h_stride; } attr_t;
typedef struct { uint32_t index; void *buf; uint32_t size; uint8_t pass_through; int type, fmt; } input_t;
typedef struct { uint8_t want_float, is_prealloc; uint32_t index; void *buf; uint32_t size; } output_t;
enum { F32 = 0, F16 = 1, I64 = 8, NCHW = 0, NHWC = 1, UNDEFINED = 3, MAX = 96 };
typedef struct { OrtSession *s; int n[2]; char *names[2][MAX]; attr_t a[2][MAX]; OrtValue *in[MAX], *out[MAX]; void *data[MAX]; char custom[1024]; } ctx_t;
static const OrtApi *o; static OrtEnv *env; static OrtMemoryInfo *mem; static OrtAllocator *al;
static int bad(OrtStatus *s) { if (!s) return 0; fprintf(stderr, "fake rknn: %s\n", o->GetErrorMessage(s)); return -1; }
#define DO(x) if (bad(x)) return -1

int rknn_init(uint64_t *out, void *model, uint32_t size, uint32_t flag, void *ext) {
  OrtSessionOptions *so; ctx_t *c = calloc(1, sizeof *c); (void)flag; (void)ext;
  if (!o) { o = OrtGetApiBase()->GetApi(16); DO(o->CreateEnv(ORT_LOGGING_LEVEL_ERROR, "fake", &env)); DO(o->CreateCpuMemoryInfo(OrtArenaAllocator, OrtMemTypeDefault, &mem)); DO(o->GetAllocatorWithDefaultOptions(&al)); }
  DO(o->CreateSessionOptions(&so)); DO(o->SetIntraOpNumThreads(so, 4));
  if (size) { DO(o->CreateSessionFromArray(env, model, size, so, &c->s)); } else { DO(o->CreateSession(env, model, so, &c->s)); }
  size_t n[2]; DO(o->SessionGetInputCount(c->s, &n[0])); DO(o->SessionGetOutputCount(c->s, &n[1]));
  for (int w = 0; w < 2; w++) { c->n[w] = n[w]; for (int i = 0; i < c->n[w]; i++) {
    OrtTypeInfo *ti; const OrtTensorTypeAndShapeInfo *si; size_t d; int64_t dim[16]; ONNXTensorElementDataType t; attr_t *a = &c->a[w][i];
    if (w) { DO(o->SessionGetOutputName(c->s, i, al, &c->names[1][i])); DO(o->SessionGetOutputTypeInfo(c->s, i, &ti)); } else { DO(o->SessionGetInputName(c->s, i, al, &c->names[0][i])); DO(o->SessionGetInputTypeInfo(c->s, i, &ti)); }
    DO(o->CastTypeInfoToTensorInfo(ti, &si)); DO(o->GetDimensionsCount(si, &d)); DO(o->GetDimensions(si, dim, d)); DO(o->GetTensorElementType(si, &t));
    a->index = i; a->n_dims = d; a->n_elems = 1; for (size_t k = 0; k < d; k++) { a->dims[k] = dim[k]; a->n_elems *= dim[k]; }
    a->type = t == ONNX_TENSOR_ELEMENT_DATA_TYPE_INT64 ? I64 : F16; a->fmt = d == 4 ? (w ? NCHW : NHWC) : UNDEFINED; a->size = a->n_elems * (a->type == I64 ? 8 : 2); snprintf(a->name, 256, "%s", c->names[w][i]);
    if (!w && d == 4) { a->dims[1] = dim[2]; a->dims[2] = dim[3]; a->dims[3] = dim[1]; }  /* inputs are pictures: height, width, channels */
  } }
  OrtModelMetadata *md; char **keys; int64_t nk; DO(o->SessionGetModelMetadata(c->s, &md)); DO(o->ModelMetadataGetCustomMetadataMapKeys(md, al, &keys, &nk));
  for (int64_t i = 0; i < nk; i++) { char *v; DO(o->ModelMetadataLookupCustomMetadataMap(md, al, keys[i], &v)); size_t l = strlen(c->custom); snprintf(c->custom + l, sizeof c->custom - l, "%s%s=%s", l ? ";" : "", keys[i], v); }
  *out = (uint64_t)c; return 0;
}
int rknn_query(uint64_t h, int cmd, void *info, uint32_t size) {
  ctx_t *c = (ctx_t *)h; attr_t *a = info;
  if (cmd == 0) { ((uint32_t *)info)[0] = c->n[0]; ((uint32_t *)info)[1] = c->n[1]; }
  else if (cmd == 1 || cmd == 2) { if (size != sizeof(attr_t) || (int)a->index >= c->n[cmd - 1]) return -5; *a = c->a[cmd - 1][a->index]; }
  else if (cmd == 5) { memset(info, 0, 512); strcpy(info, "fake for tests"); strcpy((char *)info + 256, "none"); }
  else if (cmd == 7) memcpy(info, c->custom, 1024);
  else return -5;
  return 0;
}
int rknn_inputs_set(uint64_t h, uint32_t n, input_t *in) {
  ctx_t *c = (ctx_t *)h;
  for (uint32_t i = 0; i < n; i++) {
    int x = in[i].index; attr_t *a = &c->a[0][x]; int64_t d[16]; size_t unit = a->type == I64 ? 8 : 4;
    if (in[i].size != a->n_elems * unit || in[i].type != (a->type == I64 ? I64 : F32)) { fprintf(stderr, "fake rknn: input %d has %u bytes of type %d, wanted %zu\n", x, in[i].size, in[i].type, a->n_elems * unit); return -5; }
    if (in[i].fmt != a->fmt) { fprintf(stderr, "fake rknn: input %d has format %d, wanted %d\n", x, in[i].fmt, a->fmt); return -5; }
    c->data[x] = realloc(c->data[x], in[i].size); for (uint32_t k = 0; k < a->n_dims; k++) d[k] = a->dims[k];
    if (a->n_dims == 4) {
      size_t H = a->dims[1], W = a->dims[2], C = a->dims[3]; d[1] = C; d[2] = H; d[3] = W;
      for (size_t b = 0; b < a->dims[0]; b++) for (size_t y = 0; y < H; y++) for (size_t z = 0; z < W; z++) for (size_t q = 0; q < C; q++)
        ((float *)c->data[x])[((b * C + q) * H + y) * W + z] = ((float *)in[i].buf)[((b * H + y) * W + z) * C + q];
    } else memcpy(c->data[x], in[i].buf, in[i].size);
    if (c->in[x]) o->ReleaseValue(c->in[x]);
    DO(o->CreateTensorWithDataAsOrtValue(mem, c->data[x], in[i].size, d, a->n_dims, a->type == I64 ? ONNX_TENSOR_ELEMENT_DATA_TYPE_INT64 : ONNX_TENSOR_ELEMENT_DATA_TYPE_FLOAT, &c->in[x]));
  }
  return 0;
}
int rknn_run(uint64_t h, void *ext) {
  ctx_t *c = (ctx_t *)h; (void)ext;
  for (int i = 0; i < c->n[1]; i++) if (c->out[i]) { o->ReleaseValue(c->out[i]); c->out[i] = 0; }
  DO(o->Run(c->s, 0, (const char *const *)c->names[0], (const OrtValue *const *)c->in, c->n[0], (const char *const *)c->names[1], c->n[1], c->out)); return 0;
}
int rknn_outputs_get(uint64_t h, uint32_t n, output_t *out, void *ext) {
  ctx_t *c = (ctx_t *)h; (void)ext;
  for (uint32_t i = 0; i < n; i++) { void *p; attr_t *a = &c->a[1][out[i].index]; uint32_t size = a->n_elems * (a->type == I64 ? 8 : 4);
    DO(o->GetTensorMutableData(c->out[out[i].index], &p)); if (out[i].is_prealloc) { if (out[i].size != size) return -5; memcpy(out[i].buf, p, size); } else { out[i].buf = p; out[i].size = size; } }
  return 0;
}
int rknn_outputs_release(uint64_t h, uint32_t n, output_t *out) { (void)h; (void)n; (void)out; return 0; }
int rknn_destroy(uint64_t h) { ctx_t *c = (ctx_t *)h; o->ReleaseSession(c->s); return 0; }
int rknn_set_core_mask(uint64_t h, int mask) { (void)h; (void)mask; return 0; }
int rknn_dup_context(uint64_t *h, uint64_t *out) { *out = *h; return -1; }
