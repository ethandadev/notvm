/* A tiny Direct3D 9 test: makes a HAL device on a window, prints the adapter, draws a green triangle on a red background
 * (fixed function, pre-transformed vertices), reads the render target back and checks it, then times 300 frames.
 * Build:  x86_64-w64-mingw32-gcc -O2 -o d3d9_tri.exe d3d9_tri.c -ld3d9 -luuid -lgdi32
 * Exit code 0 only if the pixels are right. */
#define COBJMACROS
#include <windows.h>
#include <d3d9.h>
#include <stdio.h>

struct V { float x, y, z, rhw; DWORD c; };

int main(void)
{
    HWND w = CreateWindowA("STATIC", "d3d9", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 0, 0, 256, 256, NULL, NULL, NULL, NULL);
    IDirect3D9 *d3d = Direct3DCreate9(D3D_SDK_VERSION);
    if (!d3d) { printf("Direct3DCreate9 failed\n"); return 2; }
    D3DADAPTER_IDENTIFIER9 id; IDirect3D9_GetAdapterIdentifier(d3d, 0, 0, &id);
    printf("adapter: %s (driver %s)\n", id.Description, id.Driver);
    D3DPRESENT_PARAMETERS pp = {256, 256, D3DFMT_X8R8G8B8, 1, D3DMULTISAMPLE_NONE, 0, D3DSWAPEFFECT_DISCARD, w, TRUE, FALSE, D3DFMT_UNKNOWN, 0, 0, D3DPRESENT_INTERVAL_IMMEDIATE};
    IDirect3DDevice9 *dev = NULL;
    HRESULT hr = IDirect3D9_CreateDevice(d3d, 0, D3DDEVTYPE_HAL, w, D3DCREATE_SOFTWARE_VERTEXPROCESSING, &pp, &dev);
    if (FAILED(hr)) { printf("CreateDevice failed: 0x%08lx\n", (unsigned long)hr); return 2; }
    IDirect3DSurface9 *rt, *sys;
    IDirect3DDevice9_GetRenderTarget(dev, 0, &rt);
    IDirect3DDevice9_CreateOffscreenPlainSurface(dev, 256, 256, D3DFMT_X8R8G8B8, D3DPOOL_SYSTEMMEM, &sys, NULL);
    struct V tri[3] = {{20, 230, 0.5f, 1, 0xff00ff00}, {128, 20, 0.5f, 1, 0xff00ff00}, {236, 230, 0.5f, 1, 0xff00ff00}};
    LARGE_INTEGER f, t0, t1; QueryPerformanceFrequency(&f); QueryPerformanceCounter(&t0);
    int frames = 300;
    for (int i = 0; i < frames; i++) {
        IDirect3DDevice9_Clear(dev, 0, NULL, D3DCLEAR_TARGET, 0xffff0000, 1, 0);
        IDirect3DDevice9_BeginScene(dev);
        IDirect3DDevice9_SetFVF(dev, D3DFVF_XYZRHW | D3DFVF_DIFFUSE);
        IDirect3DDevice9_DrawPrimitiveUP(dev, D3DPT_TRIANGLELIST, 1, tri, sizeof(struct V));
        IDirect3DDevice9_EndScene(dev);
        IDirect3DDevice9_GetRenderTargetData(dev, rt, sys);   /* waits for the GPU */
        if (i == frames - 1) {
            D3DLOCKED_RECT lr; IDirect3DSurface9_LockRect(sys, &lr, NULL, D3DLOCK_READONLY);
            DWORD c = ((DWORD *)((char *)lr.pBits + 150 * lr.Pitch))[128], e = ((DWORD *)lr.pBits)[2];
            QueryPerformanceCounter(&t1);
            printf("centre pixel: %08lx, corner: %08lx\n", (unsigned long)c, (unsigned long)e);
            printf("%d frames in %.2f s = %.1f fps (draw + readback)\n", frames, (double)(t1.QuadPart - t0.QuadPart) / f.QuadPart,
                   frames * (double)f.QuadPart / (t1.QuadPart - t0.QuadPart));
            return ((c & 0xffffff) == 0x00ff00 && (e & 0xffffff) == 0xff0000) ? 0 : 4;
        }
    }
    return 0;
}
