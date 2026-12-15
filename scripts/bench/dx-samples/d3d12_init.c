/* A tiny Direct3D 12 test: creates a device at feature level 11_0 (then 12_0, 12_1 if it works), a direct command queue, a
 * command list, submits an empty list, and waits for its fence. Prints what happened at each step; exit code 0 if the fence
 * was reached. Build: x86_64-w64-mingw32-gcc -O2 -o d3d12_init.exe d3d12_init.c -ld3d12 -ldxgi -luuid */
#define COBJMACROS
#include <windows.h>
#include <d3d12.h>
#include <dxgi1_4.h>
#include <stdio.h>

int main(void)
{
    D3D_FEATURE_LEVEL levels[] = {D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_12_0, D3D_FEATURE_LEVEL_12_1};
    ID3D12Device *dev = NULL;
    HRESULT hr = D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&dev);
    printf("D3D12CreateDevice(11_0): 0x%08lx\n", (unsigned long)hr);
    if (FAILED(hr)) return 2;
    for (int i = 1; i < 3; i++) {
        ID3D12Device *d2 = NULL;
        hr = D3D12CreateDevice(NULL, levels[i], &IID_ID3D12Device, (void **)&d2);
        printf("  feature level 0x%x: %s\n", levels[i], SUCCEEDED(hr) ? "yes" : "no");
        if (d2) ID3D12Device_Release(d2);
    }
    D3D12_COMMAND_QUEUE_DESC qd = {D3D12_COMMAND_LIST_TYPE_DIRECT, 0, 0, 0};
    ID3D12CommandQueue *q; ID3D12CommandAllocator *a; ID3D12GraphicsCommandList *l; ID3D12Fence *f;
    hr = ID3D12Device_CreateCommandQueue(dev, &qd, &IID_ID3D12CommandQueue, (void **)&q); printf("CreateCommandQueue: 0x%08lx\n", (unsigned long)hr);
    ID3D12Device_CreateCommandAllocator(dev, D3D12_COMMAND_LIST_TYPE_DIRECT, &IID_ID3D12CommandAllocator, (void **)&a);
    hr = ID3D12Device_CreateCommandList(dev, 0, D3D12_COMMAND_LIST_TYPE_DIRECT, a, NULL, &IID_ID3D12GraphicsCommandList, (void **)&l); printf("CreateCommandList: 0x%08lx\n", (unsigned long)hr);
    ID3D12GraphicsCommandList_Close(l);
    ID3D12Device_CreateFence(dev, 0, D3D12_FENCE_FLAG_NONE, &IID_ID3D12Fence, (void **)&f);
    ID3D12CommandQueue_ExecuteCommandLists(q, 1, (ID3D12CommandList **)&l);
    ID3D12CommandQueue_Signal(q, f, 1);
    HANDLE ev = CreateEventA(NULL, FALSE, FALSE, NULL);
    ID3D12Fence_SetEventOnCompletion(f, 1, ev);
    DWORD w = WaitForSingleObject(ev, 10000);
    printf("fence wait: %s\n", w == WAIT_OBJECT_0 ? "reached" : "timed out");
    return w == WAIT_OBJECT_0 ? 0 : 4;
}
