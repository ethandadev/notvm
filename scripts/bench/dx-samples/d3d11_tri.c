/* A tiny Direct3D 11 test: makes a hardware device, prints the adapter and feature level, draws a green triangle on a
 * red background into a 256x256 texture, reads the pixels back and checks them, then times 300 frames.
 * Build:  x86_64-w64-mingw32-gcc -O2 -o d3d11_tri.exe d3d11_tri.c -ld3d11 -ldxgi -ld3dcompiler_47 -luuid
 * Exit code 0 only if the pixels are right. */
#define COBJMACROS
#include <windows.h>
#include <d3d11.h>
#include <d3dcompiler.h>
#include <stdio.h>

static const char *src =
 "float4 vs(uint id:SV_VertexID):SV_Position{float2 p[3]={float2(-0.8,-0.8),float2(0,0.8),float2(0.8,-0.8)};return float4(p[id],0,1);}"
 "float4 ps():SV_Target{return float4(0,1,0,1);}";

int main(void)
{
    D3D_FEATURE_LEVEL want[] = {D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_10_1, D3D_FEATURE_LEVEL_10_0}, got = 0;
    ID3D11Device *dev = NULL; ID3D11DeviceContext *ctx = NULL;
    HRESULT hr = D3D11CreateDevice(NULL, D3D_DRIVER_TYPE_HARDWARE, NULL, 0, want, 3, D3D11_SDK_VERSION, &dev, &got, &ctx);
    if (FAILED(hr)) { printf("D3D11CreateDevice failed: 0x%08lx\n", (unsigned long)hr); return 2; }
    IDXGIDevice *dxd; IDXGIAdapter *ad; DXGI_ADAPTER_DESC d;
    ID3D11Device_QueryInterface(dev, &IID_IDXGIDevice, (void **)&dxd);
    IDXGIDevice_GetAdapter(dxd, &ad); IDXGIAdapter_GetDesc(ad, &d);
    printf("adapter: %ls\nfeature level: 0x%x\n", d.Description, got);

    D3D11_TEXTURE2D_DESC td = {256, 256, 1, 1, DXGI_FORMAT_R8G8B8A8_UNORM, {1, 0}, D3D11_USAGE_DEFAULT, D3D11_BIND_RENDER_TARGET, 0, 0};
    ID3D11Texture2D *rt, *st; ID3D11RenderTargetView *rtv;
    ID3D11Device_CreateTexture2D(dev, &td, NULL, &rt);
    ID3D11Device_CreateRenderTargetView(dev, (ID3D11Resource *)rt, NULL, &rtv);
    td.Usage = D3D11_USAGE_STAGING; td.BindFlags = 0; td.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
    ID3D11Device_CreateTexture2D(dev, &td, NULL, &st);

    ID3DBlob *vb = NULL, *pb = NULL, *err = NULL;
    const char *vp = got >= D3D_FEATURE_LEVEL_11_0 ? "vs_5_0" : "vs_4_0", *pp = got >= D3D_FEATURE_LEVEL_11_0 ? "ps_5_0" : "ps_4_0";
    if (FAILED(D3DCompile(src, strlen(src), NULL, NULL, NULL, "vs", vp, 0, 0, &vb, &err))) { printf("compile vs failed: %s\n", err ? (char *)ID3D10Blob_GetBufferPointer(err) : "?"); return 3; }
    if (FAILED(D3DCompile(src, strlen(src), NULL, NULL, NULL, "ps", pp, 0, 0, &pb, &err))) { printf("compile ps failed\n"); return 3; }
    ID3D11VertexShader *vs; ID3D11PixelShader *ps;
    ID3D11Device_CreateVertexShader(dev, ID3D10Blob_GetBufferPointer(vb), ID3D10Blob_GetBufferSize(vb), NULL, &vs);
    ID3D11Device_CreatePixelShader(dev, ID3D10Blob_GetBufferPointer(pb), ID3D10Blob_GetBufferSize(pb), NULL, &ps);

    D3D11_VIEWPORT vp1 = {0, 0, 256, 256, 0, 1};
    float red[4] = {1, 0, 0, 1};
    LARGE_INTEGER f, t0, t1; QueryPerformanceFrequency(&f); QueryPerformanceCounter(&t0);
    int frames = 300;
    for (int i = 0; i < frames; i++) {
        ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &rtv, NULL);
        ID3D11DeviceContext_RSSetViewports(ctx, 1, &vp1);
        ID3D11DeviceContext_ClearRenderTargetView(ctx, rtv, red);
        ID3D11DeviceContext_VSSetShader(ctx, vs, NULL, 0);
        ID3D11DeviceContext_PSSetShader(ctx, ps, NULL, 0);
        ID3D11DeviceContext_IASetPrimitiveTopology(ctx, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        ID3D11DeviceContext_Draw(ctx, 3, 0);
        ID3D11DeviceContext_CopyResource(ctx, (ID3D11Resource *)st, (ID3D11Resource *)rt);
        D3D11_MAPPED_SUBRESOURCE m;
        ID3D11DeviceContext_Map(ctx, (ID3D11Resource *)st, 0, D3D11_MAP_READ, 0, &m);   /* waits for the GPU */
        if (i == frames - 1) {
            unsigned char *c = (unsigned char *)m.pData + 128 * m.RowPitch + 128 * 4, *e = (unsigned char *)m.pData + 4;
            printf("centre pixel: %d %d %d, corner: %d %d %d\n", c[0], c[1], c[2], e[0], e[1], e[2]);
            ID3D11DeviceContext_Unmap(ctx, (ID3D11Resource *)st, 0);
            QueryPerformanceCounter(&t1);
            printf("%d frames in %.2f s = %.1f fps (draw + readback)\n", frames, (double)(t1.QuadPart - t0.QuadPart) / f.QuadPart,
                   frames * (double)f.QuadPart / (t1.QuadPart - t0.QuadPart));
            return (c[0] == 0 && c[1] == 255 && e[0] == 255 && e[1] == 0) ? 0 : 4;
        }
        ID3D11DeviceContext_Unmap(ctx, (ID3D11Resource *)st, 0);
    }
    return 0;
}
