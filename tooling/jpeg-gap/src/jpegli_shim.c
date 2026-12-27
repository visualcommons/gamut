/* `cjpegli`'s YCbCr encode, at any chroma sampling and with or without `--std_quant`.
 *
 * `jpegli-oracle`, which supplies the library this calls, exposes that encode only at 4:4:4 with
 * jpegli's own tables. The declarations below are jpegli's own (libjxl v0.11.2,
 * `lib/jpegli/encode.h`): it is libjpeg's API renamed, over libjpeg's structures, and
 * `jpegli_CreateCompress` refuses a caller whose structures have another size. */

#include <setjmp.h>
#include <stddef.h>
#include <stdio.h> /* jpeglib.h needs FILE */
#include <stdlib.h>
#include <string.h>

#include <jpeglib.h>

struct jpeg_error_mgr *jpegli_std_error(struct jpeg_error_mgr *err);
void jpegli_CreateCompress(j_compress_ptr cinfo, int version, size_t structsize);
void jpegli_mem_dest(j_compress_ptr cinfo, unsigned char **outbuffer, unsigned long *outsize);
void jpegli_use_standard_quant_tables(j_compress_ptr cinfo);
void jpegli_set_defaults(j_compress_ptr cinfo);
void jpegli_enable_adaptive_quantization(j_compress_ptr cinfo, boolean value);
float jpegli_quality_to_distance(int quality);
void jpegli_set_distance(j_compress_ptr cinfo, float distance, boolean force_baseline);
void jpegli_set_progressive_level(j_compress_ptr cinfo, int level);
void jpegli_start_compress(j_compress_ptr cinfo, boolean write_all_tables);
JDIMENSION jpegli_write_scanlines(j_compress_ptr cinfo, JSAMPARRAY scanlines, JDIMENSION num_lines);
void jpegli_finish_compress(j_compress_ptr cinfo);
void jpegli_destroy_compress(j_compress_ptr cinfo);

struct error_mgr {
  struct jpeg_error_mgr pub;
  jmp_buf env;
};

static void error_exit(j_common_ptr cinfo) { longjmp(((struct error_mgr *)cinfo->err)->env, 1); }

/* Encodes interleaved `rgb` as `cjpegli -q QUALITY` does: adaptive quantization, progressive level
 * 2 and fitted Huffman tables, with luma sampled `h0 x v0` and chroma 1x1. The settings are made in
 * the order `EncodeJpeg` (libjxl, `lib/extras/enc/jpegli.cc`) makes them. Returns 0 and a malloc'd
 * `*out`, or 1 on a jpegli error. */
int jpeg_gap_cjpegli(const unsigned char *rgb, unsigned int width, unsigned int height, int quality,
                     int std_quant, int h0, int v0, unsigned char **out, size_t *out_len) {
  struct jpeg_compress_struct cinfo;
  struct error_mgr jerr;
  unsigned char *mem = NULL;
  unsigned long mem_size = 0;

  memset(&cinfo, 0, sizeof(cinfo));
  cinfo.err = jpegli_std_error(&jerr.pub);
  jerr.pub.error_exit = error_exit;
  if (setjmp(jerr.env)) {
    jpegli_destroy_compress(&cinfo);
    return 1;
  }
  jpegli_CreateCompress(&cinfo, JPEG_LIB_VERSION, sizeof(cinfo));
  jpegli_mem_dest(&cinfo, &mem, &mem_size);
  cinfo.image_width = width;
  cinfo.image_height = height;
  cinfo.input_components = 3;
  cinfo.in_color_space = JCS_RGB;
  if (std_quant) jpegli_use_standard_quant_tables(&cinfo);
  jpegli_set_defaults(&cinfo);
  for (int c = 0; c < cinfo.num_components; c++) {
    cinfo.comp_info[c].h_samp_factor = c == 0 ? h0 : 1;
    cinfo.comp_info[c].v_samp_factor = c == 0 ? v0 : 1;
  }
  jpegli_enable_adaptive_quantization(&cinfo, TRUE);
  jpegli_set_distance(&cinfo, jpegli_quality_to_distance(quality), TRUE);
  jpegli_set_progressive_level(&cinfo, 2);
  cinfo.optimize_coding = TRUE;
  jpegli_start_compress(&cinfo, TRUE);
  while (cinfo.next_scanline < height) {
    JSAMPROW row = (JSAMPROW)(rgb + (size_t)cinfo.next_scanline * width * 3);
    jpegli_write_scanlines(&cinfo, &row, 1);
  }
  jpegli_finish_compress(&cinfo);
  jpegli_destroy_compress(&cinfo);
  *out = mem;
  *out_len = mem_size;
  return 0;
}

void jpeg_gap_free(void *p) { free(p); }
