// What the check of a shader's text takes and refuses of registers declared twice and of too many (patch 0033). It runs
// on the Mac, against the library that `scripts/fuzz-virgl.sh build` makes (under build/fuzz-virgl):
//
//   F=build/fuzz-virgl; S=$(echo $F/virgl-work/virglrenderer-*/src)
//   $(brew --prefix llvm)/bin/clang -fsanitize=address -DHAVE_CONFIG_H -include $F/virgl-work/build/config.h \
//       -I$S -I$S/gallium/include -I$S/gallium/auxiliary -I$S/gallium/auxiliary/util -I$S/mesa -I$S/mesa/compat \
//       patches/virglrenderer/tests/declarations.c $F/virgl/lib/libvirglrenderer.a $(pkg-config --libs epoxy) \
//       -framework OpenGL -framework IOSurface -framework CoreFoundation -o $F/declarations && $F/declarations
#include <stdbool.h>
#include <stdio.h>
#include <string.h>

#include "pipe/p_shader_tokens.h"
#include "tgsi/tgsi_text.h"

#define VERTEX "VERT\n"
#define END "MOV OUT[0], IN[0]\nEND\n"

static int failed;

static void expect(const char *name, const char *text, bool accepted)
{
   static struct tgsi_token tokens[1 << 16];
   bool is = tgsi_text_translate(text, tokens, sizeof(tokens) / sizeof(tokens[0]));
   if (is != accepted)
      failed = 1;
   printf("%s %s: %s\n", is == accepted ? "ok  " : "FAIL", name, is ? "accepted" : "refused");
}

int main(void)
{
   expect("plain", VERTEX "DCL IN[0]\nDCL OUT[0], POSITION\n" END, true);
   expect("an input declared by its parts",
          "FRAG\nDCL IN[0].x, GENERIC[0], PERSPECTIVE\nDCL IN[0].yzw, GENERIC[0], PERSPECTIVE\nDCL OUT[0], COLOR\n" END, true);
   expect("two arrays of outputs in the same registers",
          VERTEX "DCL IN[0]\nDCL OUT[0], POSITION\nDCL OUT[1..2].xy, ARRAY(1), GENERIC[0]\n"
                 "DCL OUT[1..2].zw, ARRAY(2), GENERIC[2]\n" END, true);

   static char many[1 << 14];
   strcpy(many, VERTEX "DCL IN[0]\nDCL OUT[0], POSITION\n");
   for (int i = 0; i < 100; i++)
      strcat(many, "DCL TEMP[0..65535]\n");
   strcat(many, END);
   expect("65536 registers declared a hundred times", many, false);
   return failed;
}
