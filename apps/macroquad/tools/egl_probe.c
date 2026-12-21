/* EGL hardware-renderer probe (Phase 4 diagnostics).
 *
 * Opens a Wayland, X11, or surfaceless EGL display, creates a pbuffer +
 * OpenGL context, and prints GL_VENDOR/GL_RENDERER/GL_VERSION/GLSL.
 * Used to identify the *actual* renderer Mesa selects in a given
 * environment — the decisive evidence for hardware vs software GL.
 *
 * Build: cc tools/egl_probe.c -ldl -o /tmp/opencode/egl_probe
 * Usage: egl_probe [wayland|surfaceless|x11]
 */
#include <dlfcn.h>
#include <stdio.h>
#include <string.h>

typedef void *EGLDisplay, *EGLConfig, *EGLSurface, *EGLContext;
typedef int EGLint;
typedef unsigned int EGLenum, EGLBoolean;

#define EGL_NO_DISPLAY ((void *)0)
#define EGL_DEFAULT_DISPLAY ((void *)0)
#define EGL_TRUE 1
#define EGL_PLATFORM_WAYLAND_KHR 0x31D8
#define EGL_PLATFORM_X11_KHR 0x31D5
#define EGL_PLATFORM_SURFACELESS_MESA 0x31DD
#define EGL_SURFACE_TYPE 0x3033
#define EGL_PBUFFER_BIT 0x0001
#define EGL_RED_SIZE 0x3024
#define EGL_GREEN_SIZE 0x3023
#define EGL_BLUE_SIZE 0x3022
#define EGL_ALPHA_SIZE 0x3021
#define EGL_RENDERABLE_TYPE 0x3040
#define EGL_OPENGL_BIT 0x0008
#define EGL_NONE 0x3000
#define EGL_WIDTH 0x3057
#define EGL_HEIGHT 0x3056
#define EGL_OPENGL_API 0x30A2
#define GL_VENDOR 0x1F00
#define GL_RENDERER 0x1F01
#define GL_VERSION 0x1F02
#define GL_SHADING_LANGUAGE_VERSION 0x8B8C

int main(int argc, char **argv) {
    void *egl = dlopen("libEGL.so.1", RTLD_NOW);
    if (!egl) { printf("no libEGL: %s\n", dlerror()); return 1; }
    void *gl = dlopen("libGL.so.1", RTLD_NOW);
    if (!gl) { printf("no libGL: %s\n", dlerror()); return 1; }

    EGLDisplay (*eglGetPlatformDisplay)(EGLenum, void *, const EGLint *) =
        dlsym(egl, "eglGetPlatformDisplay");
    EGLBoolean (*eglInitialize)(EGLDisplay, EGLint *, EGLint *) = dlsym(egl, "eglInitialize");
    EGLBoolean (*eglBindAPI)(int) = dlsym(egl, "eglBindAPI");
    EGLBoolean (*eglChooseConfig)(EGLDisplay, const EGLint *, EGLConfig *, EGLint, EGLint *) =
        dlsym(egl, "eglChooseConfig");
    EGLSurface (*eglCreatePbufferSurface)(EGLDisplay, EGLConfig, const EGLint *) =
        dlsym(egl, "eglCreatePbufferSurface");
    EGLContext (*eglCreateContext)(EGLDisplay, EGLConfig, EGLContext, const EGLint *) =
        dlsym(egl, "eglCreateContext");
    EGLBoolean (*eglMakeCurrent)(EGLDisplay, EGLSurface, EGLSurface, EGLContext) =
        dlsym(egl, "eglMakeCurrent");
    const char *(*glGetString)(int) = dlsym(gl, "glGetString");

    if (!eglGetPlatformDisplay || !eglInitialize || !glGetString) {
        printf("missing EGL/GL entrypoints\n");
        return 1;
    }

    const char *plat = argc > 1 ? argv[1] : "wayland";
    EGLenum which = EGL_PLATFORM_WAYLAND_KHR;
    if (strcmp(plat, "surfaceless") == 0) which = EGL_PLATFORM_SURFACELESS_MESA;
    if (strcmp(plat, "x11") == 0) which = EGL_PLATFORM_X11_KHR;

    EGLDisplay dpy = eglGetPlatformDisplay(which, EGL_DEFAULT_DISPLAY, NULL);
    if (dpy == EGL_NO_DISPLAY) { printf("%s: no display\n", plat); return 1; }
    EGLint maj = 0, min = 0;
    if (!eglInitialize(dpy, &maj, &min)) { printf("%s: eglInitialize failed\n", plat); return 1; }
    printf("%s: EGL %d.%d\n", plat, maj, min);

    if (!eglBindAPI(EGL_OPENGL_API)) { printf("%s: no OpenGL API\n", plat); return 1; }
    EGLint cfg_attrs[] = {EGL_SURFACE_TYPE, EGL_PBUFFER_BIT,
                          EGL_RED_SIZE, 8, EGL_GREEN_SIZE, 8, EGL_BLUE_SIZE, 8,
                          EGL_ALPHA_SIZE, 8, EGL_RENDERABLE_TYPE, EGL_OPENGL_BIT, EGL_NONE};
    EGLConfig cfg;
    EGLint num = 0;
    if (!eglChooseConfig(dpy, cfg_attrs, &cfg, 1, &num) || num < 1) {
        printf("%s: no config (no usable driver)\n", plat);
        return 1;
    }
    EGLint pb_attrs[] = {EGL_WIDTH, 64, EGL_HEIGHT, 64, EGL_NONE};
    EGLSurface surf = eglCreatePbufferSurface(dpy, cfg, pb_attrs);
    EGLContext ctx = eglCreateContext(dpy, cfg, EGL_NO_DISPLAY /* no share */, (EGLint[]){EGL_NONE});
    if (ctx == EGL_NO_DISPLAY) { printf("%s: no context\n", plat); return 1; }
    if (!eglMakeCurrent(dpy, surf, surf, ctx)) { printf("%s: makeCurrent failed\n", plat); return 1; }
    printf("%s: gl.vendor   = %s\n", plat, glGetString(GL_VENDOR));
    printf("%s: gl.renderer = %s\n", plat, glGetString(GL_RENDERER));
    printf("%s: gl.version  = %s\n", plat, glGetString(GL_VERSION));
    printf("%s: gl.glsl     = %s\n", plat, glGetString(GL_SHADING_LANGUAGE_VERSION));
    return 0;
}
