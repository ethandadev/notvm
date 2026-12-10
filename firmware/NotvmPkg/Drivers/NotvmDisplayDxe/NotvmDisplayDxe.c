/** @file
  NotvmDisplayDxe: UEFI graphics output on the linear framebuffer that the notvm VMM describes with a
  "simple-framebuffer" device tree node. The mode is fixed: 32-bit x8r8g8b8 at the size the VMM chose.

  SPDX-License-Identifier: Apache-2.0 OR MIT
**/

#include <Uefi.h>

#include <Library/BaseLib.h>
#include <Library/DebugLib.h>
#include <Library/DevicePathLib.h>
#include <Library/DxeServicesTableLib.h>
#include <Library/FrameBufferBltLib.h>
#include <Library/MemoryAllocationLib.h>
#include <Library/UefiBootServicesTableLib.h>

#include <Protocol/DevicePath.h>
#include <Protocol/FdtClient.h>
#include <Protocol/GraphicsOutput.h>

#pragma pack(1)
typedef struct {
  VENDOR_DEVICE_PATH          Vendor;
  EFI_DEVICE_PATH_PROTOCOL    End;
} DISPLAY_DEVICE_PATH;
#pragma pack()

STATIC DISPLAY_DEVICE_PATH  mDevicePath = {
  {
    {
      HARDWARE_DEVICE_PATH,
      HW_VENDOR_DP,
      {
        (UINT8)sizeof (VENDOR_DEVICE_PATH),
        (UINT8)(sizeof (VENDOR_DEVICE_PATH) >> 8)
      }
    },
    { 0x2a7e91c4, 0x5b0d, 0x4f3a, { 0x8e, 0x61, 0xd4, 0x0b, 0x7c, 0x93, 0x1a, 0x55 }
    }
  },
  {
    END_DEVICE_PATH_TYPE,
    END_ENTIRE_DEVICE_PATH_SUBTYPE,
    { sizeof (EFI_DEVICE_PATH_PROTOCOL), 0 }
  }
};

STATIC EFI_GRAPHICS_OUTPUT_MODE_INFORMATION  mModeInfo;
STATIC EFI_GRAPHICS_OUTPUT_PROTOCOL_MODE     mMode;
STATIC FRAME_BUFFER_CONFIGURE                *mBltConfigure;

STATIC
EFI_STATUS
EFIAPI
DisplayQueryMode (
  IN  EFI_GRAPHICS_OUTPUT_PROTOCOL          *This,
  IN  UINT32                                ModeNumber,
  OUT UINTN                                 *SizeOfInfo,
  OUT EFI_GRAPHICS_OUTPUT_MODE_INFORMATION  **Info
  )
{
  if ((ModeNumber >= mMode.MaxMode) || (SizeOfInfo == NULL) || (Info == NULL)) {
    return EFI_INVALID_PARAMETER;
  }

  *Info = AllocateCopyPool (sizeof (mModeInfo), &mModeInfo);
  if (*Info == NULL) {
    return EFI_OUT_OF_RESOURCES;
  }

  *SizeOfInfo = sizeof (mModeInfo);
  return EFI_SUCCESS;
}

STATIC
EFI_STATUS
EFIAPI
DisplaySetMode (
  IN EFI_GRAPHICS_OUTPUT_PROTOCOL  *This,
  IN UINT32                        ModeNumber
  )
{
  EFI_GRAPHICS_OUTPUT_BLT_PIXEL  Black = { 0 };

  if (ModeNumber >= mMode.MaxMode) {
    return EFI_UNSUPPORTED;
  }

  // Setting a mode clears the screen.
  return FrameBufferBlt (
           mBltConfigure,
           &Black,
           EfiBltVideoFill,
           0,
           0,
           0,
           0,
           mModeInfo.HorizontalResolution,
           mModeInfo.VerticalResolution,
           0
           );
}

STATIC
EFI_STATUS
EFIAPI
DisplayBlt (
  IN EFI_GRAPHICS_OUTPUT_PROTOCOL       *This,
  IN EFI_GRAPHICS_OUTPUT_BLT_PIXEL      *BltBuffer  OPTIONAL,
  IN EFI_GRAPHICS_OUTPUT_BLT_OPERATION  BltOperation,
  IN UINTN                              SourceX,
  IN UINTN                              SourceY,
  IN UINTN                              DestinationX,
  IN UINTN                              DestinationY,
  IN UINTN                              Width,
  IN UINTN                              Height,
  IN UINTN                              Delta
  )
{
  return FrameBufferBlt (mBltConfigure, BltBuffer, BltOperation, SourceX, SourceY, DestinationX, DestinationY, Width, Height, Delta);
}

STATIC EFI_GRAPHICS_OUTPUT_PROTOCOL  mGraphicsOutput = {
  DisplayQueryMode,
  DisplaySetMode,
  DisplayBlt,
  &mMode
};

/**
  Read a one-cell property of the framebuffer node.
**/
STATIC
EFI_STATUS
ReadCell (
  IN  FDT_CLIENT_PROTOCOL  *FdtClient,
  IN  INT32                Node,
  IN  CONST CHAR8          *Name,
  OUT UINT32               *Value
  )
{
  EFI_STATUS  Status;
  CONST VOID  *Property;
  UINT32      Size;

  Status = FdtClient->GetNodeProperty (FdtClient, Node, Name, &Property, &Size);
  if (EFI_ERROR (Status) || (Size != sizeof (UINT32))) {
    return EFI_NOT_FOUND;
  }

  *Value = SwapBytes32 (ReadUnaligned32 (Property));
  return EFI_SUCCESS;
}

EFI_STATUS
EFIAPI
NotvmDisplayDxeEntryPoint (
  IN EFI_HANDLE        ImageHandle,
  IN EFI_SYSTEM_TABLE  *SystemTable
  )
{
  EFI_STATUS           Status;
  FDT_CLIENT_PROTOCOL  *FdtClient;
  CONST VOID           *Reg;
  UINT32               RegSize;
  INT32                Node;
  UINT64               Base;
  UINT64               Size;
  UINT32               Width;
  UINT32               Height;
  UINT32               Stride;
  UINTN                ConfigureSize;
  EFI_HANDLE           Handle;

  Status = gBS->LocateProtocol (&gFdtClientProtocolGuid, NULL, (VOID **)&FdtClient);
  ASSERT_EFI_ERROR (Status);

  Status = FdtClient->FindCompatibleNode (FdtClient, "simple-framebuffer", &Node);
  if (EFI_ERROR (Status)) {
    return EFI_UNSUPPORTED; // no screen
  }

  Status = FdtClient->GetNodeProperty (FdtClient, Node, "reg", &Reg, &RegSize);
  if (EFI_ERROR (Status) || (RegSize != 2 * sizeof (UINT64)) ||
      EFI_ERROR (ReadCell (FdtClient, Node, "width", &Width)) ||
      EFI_ERROR (ReadCell (FdtClient, Node, "height", &Height)) ||
      EFI_ERROR (ReadCell (FdtClient, Node, "stride", &Stride)))
  {
    DEBUG ((DEBUG_ERROR, "%a: incomplete framebuffer node\n", __func__));
    return EFI_UNSUPPORTED;
  }

  Base = SwapBytes64 (ReadUnaligned64 (Reg));
  Size = ALIGN_VALUE ((UINT64)Stride * Height, EFI_PAGE_SIZE);

  // Map it write-combining, so unaligned accesses by the blitter are allowed.
  Status = gDS->AddMemorySpace (EfiGcdMemoryTypeMemoryMappedIo, Base, Size, EFI_MEMORY_WC | EFI_MEMORY_XP);
  if (!EFI_ERROR (Status)) {
    Status = gDS->SetMemorySpaceAttributes (Base, Size, EFI_MEMORY_WC | EFI_MEMORY_XP);
  }

  if (EFI_ERROR (Status)) {
    DEBUG ((DEBUG_ERROR, "%a: cannot map the framebuffer: %r\n", __func__, Status));
    return Status;
  }

  mModeInfo.HorizontalResolution = Width;
  mModeInfo.VerticalResolution   = Height;
  mModeInfo.PixelFormat          = PixelBlueGreenRedReserved8BitPerColor;
  mModeInfo.PixelsPerScanLine    = Stride / sizeof (UINT32);

  mMode.MaxMode         = 1;
  mMode.Info            = &mModeInfo;
  mMode.SizeOfInfo      = sizeof (mModeInfo);
  mMode.FrameBufferBase = Base;
  mMode.FrameBufferSize = (UINTN)Stride * Height;

  ConfigureSize = 0;
  Status        = FrameBufferBltConfigure ((VOID *)(UINTN)Base, &mModeInfo, NULL, &ConfigureSize);
  if (Status != EFI_BUFFER_TOO_SMALL) {
    return EFI_UNSUPPORTED;
  }

  mBltConfigure = AllocatePool (ConfigureSize);
  if (mBltConfigure == NULL) {
    return EFI_OUT_OF_RESOURCES;
  }

  Status = FrameBufferBltConfigure ((VOID *)(UINTN)Base, &mModeInfo, mBltConfigure, &ConfigureSize);
  if (EFI_ERROR (Status)) {
    return Status;
  }

  Handle = NULL;
  return gBS->InstallMultipleProtocolInterfaces (
                &Handle,
                &gEfiDevicePathProtocolGuid,
                &mDevicePath,
                &gEfiGraphicsOutputProtocolGuid,
                &mGraphicsOutput,
                NULL
                );
}
