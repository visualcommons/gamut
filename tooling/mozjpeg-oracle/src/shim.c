/* A small `extern "C"` bridge over mozjpeg's libjpeg API (v4.1.5).
 *
 * libjpeg signals fatal errors by calling `error_exit`, which must not return, so every operation
 * `longjmp`s back to a `setjmp` here and Rust sees only return codes and, on success, a malloc'd
 * buffer it releases with `oracle_mozjpeg_free`. Every codec object is zeroed before the `setjmp`,
 * so the handler may destroy one that was never created.
 *
 * On an error the handler leaks an encoder's output buffer instead of freeing it: libjpeg's memory
 * destination replaces the buffer as it grows and tells the caller only when the stream is
 * finished, so before that the pointer held here may already have been freed. */

#include <setjmp.h>
#include <stddef.h>
#include <stdio.h> /* jpeglib.h declares FILE-based helpers */
#include <stdlib.h>
#include <string.h>

#include <jpeglib.h>

struct oracle_error_mgr {
  struct jpeg_error_mgr pub;
  jmp_buf env;
};

static void oracle_error_exit(j_common_ptr cinfo) {
  longjmp(((struct oracle_error_mgr *)cinfo->err)->env, 1);
}

/* Swallows warnings; the Rust caller only cares about the return code. */
static void oracle_emit_message(j_common_ptr cinfo, int msg_level) {
  (void)cinfo;
  (void)msg_level;
}

static struct jpeg_error_mgr *oracle_errors(struct oracle_error_mgr *err) {
  jpeg_std_error(&err->pub);
  err->pub.error_exit = oracle_error_exit;
  err->pub.emit_message = oracle_emit_message;
  return &err->pub;
}

void oracle_mozjpeg_free(void *p) { free(p); }

/* What `cjpeg`'s `-tune-*` switches set, in the order of the Rust `Tuning` (cjpeg.c,
 * `parse_switches`). */
static void apply_tuning(j_compress_ptr cinfo, int tuning) {
  static const struct {
    int base_table;
    float scale1, scale2;
    boolean weighted;
  } tunings[] = {
      {3, 14.75f, 16.5f, TRUE},  /* -tune-hvs-psnr, the default */
      {3, 12.0f, 13.0f, TRUE},   /* -tune-ms-ssim */
      {1, 11.5f, 12.75f, FALSE}, /* -tune-ssim */
      {1, 9.0f, 0.0f, FALSE},    /* -tune-psnr */
  };
  jpeg_c_set_int_param(cinfo, JINT_BASE_QUANT_TBL_IDX, tunings[tuning].base_table);
  jpeg_c_set_float_param(cinfo, JFLOAT_LAMBDA_LOG_SCALE1, tunings[tuning].scale1);
  jpeg_c_set_float_param(cinfo, JFLOAT_LAMBDA_LOG_SCALE2, tunings[tuning].scale2);
  jpeg_c_set_bool_param(cinfo, JBOOLEAN_USE_LAMBDA_WEIGHT_TBL, tunings[tuning].weighted);
}

/* An RGB source at `cjpeg`'s defaults, `-quality` and `-tune-*` applied. As in `cjpeg` without
 * `-baseline`, a table entry may exceed 255. */
static void set_up(j_compress_ptr cinfo, int quality, int tuning) {
  cinfo->input_components = 3;
  cinfo->in_color_space = JCS_RGB;
  jpeg_set_defaults(cinfo);
  apply_tuning(cinfo, tuning);
  jpeg_set_quality(cinfo, quality, FALSE);
}

/* Encodes interleaved `rgb`, luma sampled `h0 x v0` and chroma 1x1. Everything else is `cjpeg`'s
 * default: progressive with optimized scans, trellis quantization of AC and DC, and overshoot
 * deringing. Returns 0, or 1 on a libjpeg error. */
int oracle_mozjpeg_encode(const unsigned char *rgb, unsigned int width, unsigned int height,
                          int quality, int tuning, int h0, int v0, unsigned char **out,
                          size_t *out_len) {
  struct jpeg_compress_struct cinfo;
  struct oracle_error_mgr jerr;
  unsigned char *mem = NULL;
  unsigned long mem_size = 0;

  memset(&cinfo, 0, sizeof(cinfo));
  cinfo.err = oracle_errors(&jerr);
  if (setjmp(jerr.env)) {
    jpeg_destroy_compress(&cinfo);
    return 1;
  }
  jpeg_create_compress(&cinfo);
  jpeg_mem_dest(&cinfo, &mem, &mem_size);
  cinfo.image_width = width;
  cinfo.image_height = height;
  set_up(&cinfo, quality, tuning);
  for (int c = 0; c < cinfo.num_components; c++) {
    cinfo.comp_info[c].h_samp_factor = c == 0 ? h0 : 1;
    cinfo.comp_info[c].v_samp_factor = c == 0 ? v0 : 1;
  }
  jpeg_start_compress(&cinfo, TRUE);
  while (cinfo.next_scanline < cinfo.image_height) {
    JSAMPROW row = (JSAMPROW)(rgb + (size_t)cinfo.next_scanline * width * 3);
    jpeg_write_scanlines(&cinfo, &row, 1);
  }
  jpeg_finish_compress(&cinfo);
  jpeg_destroy_compress(&cinfo);
  *out = mem;
  *out_len = mem_size;
  return 0;
}

/* Writes the luma then the chroma quantization table of a `quality` encode, natural order, to
 * `tables[0..128]`. Returns 0, or 1 on a libjpeg error. */
int oracle_mozjpeg_quant_tables(int quality, int tuning, unsigned short *tables) {
  struct jpeg_compress_struct cinfo;
  struct oracle_error_mgr jerr;

  memset(&cinfo, 0, sizeof(cinfo));
  cinfo.err = oracle_errors(&jerr);
  if (setjmp(jerr.env)) {
    jpeg_destroy_compress(&cinfo);
    return 1;
  }
  jpeg_create_compress(&cinfo);
  set_up(&cinfo, quality, tuning);
  for (int t = 0; t < 2; t++) {
    for (int k = 0; k < DCTSIZE2; k++) {
      tables[t * DCTSIZE2 + k] = cinfo.quant_tbl_ptrs[t]->quantval[k];
    }
  }
  jpeg_destroy_compress(&cinfo);
  return 0;
}

/* Decodes `data` to interleaved RGB with libjpeg's defaults: the accurate integer IDCT and fancy
 * upsampling. Returns 0, 1 on a libjpeg error, or 2 on allocation failure. */
int oracle_mozjpeg_decode(const unsigned char *data, size_t len, unsigned int *width,
                          unsigned int *height, unsigned char **pixels, size_t *pixels_len) {
  struct jpeg_decompress_struct cinfo;
  struct oracle_error_mgr jerr;
  unsigned char *volatile buf = NULL;

  memset(&cinfo, 0, sizeof(cinfo));
  cinfo.err = oracle_errors(&jerr);
  if (setjmp(jerr.env)) {
    jpeg_destroy_decompress(&cinfo);
    free(buf);
    return 1;
  }
  jpeg_create_decompress(&cinfo);
  jpeg_mem_src(&cinfo, data, (unsigned long)len);
  jpeg_read_header(&cinfo, TRUE);
  cinfo.out_color_space = JCS_RGB;
  jpeg_start_decompress(&cinfo);
  const size_t stride = (size_t)cinfo.output_width * 3;
  const size_t total = stride * cinfo.output_height;
  buf = (unsigned char *)malloc(total);
  if (buf == NULL) {
    jpeg_destroy_decompress(&cinfo);
    return 2;
  }
  while (cinfo.output_scanline < cinfo.output_height) {
    JSAMPROW row = buf + (size_t)cinfo.output_scanline * stride;
    jpeg_read_scanlines(&cinfo, &row, 1);
  }
  *width = cinfo.output_width;
  *height = cinfo.output_height;
  jpeg_finish_decompress(&cinfo);
  jpeg_destroy_decompress(&cinfo);
  *pixels = buf;
  *pixels_len = total;
  return 0;
}
