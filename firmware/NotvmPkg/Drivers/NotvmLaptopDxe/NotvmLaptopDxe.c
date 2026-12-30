/** @file
  NotvmLaptopDxe: what a laptop's firmware has beside the VMM's tables.

  - The splash picture, a plain white ring on black that names nobody. BootLogoLib draws it, and
    BootGraphicsResourceTableDxe tells the OS where it is (BGRT), which may show it again while it starts.
  - The tables that EDK2 makes itself (BGRT, FPDT, XSDT, RSDP) are stamped with the build's OEM ID; this gives them
    the one of the VMM's FADT, so that a profile's tables all name one maker.

  SPDX-License-Identifier: MIT
**/

#include <Uefi.h>

#include <Guid/Acpi.h>
#include <Guid/EventGroup.h>

#include <IndustryStandard/Acpi.h>

#include <Library/BaseLib.h>
#include <Library/BaseMemoryLib.h>
#include <Library/DebugLib.h>
#include <Library/MemoryAllocationLib.h>
#include <Library/UefiBootServicesTableLib.h>
#include <Library/UefiLib.h>

#include <Protocol/PlatformLogo.h>

#define RING_SIZE   128
#define RING_OUTER  60
#define RING_INNER  50

STATIC
EFI_STATUS
EFIAPI
GetImage (
  IN     EDKII_PLATFORM_LOGO_PROTOCOL           *This,
  IN OUT UINT32                                 *Instance,
  OUT    EFI_IMAGE_INPUT                        *Image,
  OUT    EDKII_PLATFORM_LOGO_DISPLAY_ATTRIBUTE  *Attribute,
  OUT    INTN                                   *OffsetX,
  OUT    INTN                                   *OffsetY
  )
{
  EFI_GRAPHICS_OUTPUT_BLT_PIXEL  *Pixels;
  INTN                           X;
  INTN                           Y;
  INTN                           Distance;

  if ((Instance == NULL) || (Image == NULL) || (Attribute == NULL) || (OffsetX == NULL) || (OffsetY == NULL)) {
    return EFI_INVALID_PARAMETER;
  }

  if (*Instance != 0) {
    return EFI_NOT_FOUND;
  }

  // The caller frees it.
  Pixels = AllocateZeroPool (RING_SIZE * RING_SIZE * sizeof (*Pixels));
  if (Pixels == NULL) {
    return EFI_OUT_OF_RESOURCES;
  }

  for (Y = 0; Y < RING_SIZE; Y++) {
    for (X = 0; X < RING_SIZE; X++) {
      // Twice the distances, so that the centre can lie between pixels.
      Distance = (2 * X + 1 - RING_SIZE) * (2 * X + 1 - RING_SIZE) + (2 * Y + 1 - RING_SIZE) * (2 * Y + 1 - RING_SIZE);
      if ((Distance <= 4 * RING_OUTER * RING_OUTER) && (Distance >= 4 * RING_INNER * RING_INNER)) {
        SetMem (&Pixels[Y * RING_SIZE + X], 3, 0xFF);
      }
    }
  }

  (*Instance)++;
  Image->Flags  = 0;
  Image->Width  = RING_SIZE;
  Image->Height = RING_SIZE;
  Image->Bitmap = Pixels;
  *Attribute    = EdkiiPlatformLogoDisplayAttributeCenter;
  *OffsetX      = 0;
  *OffsetY      = 0;
  return EFI_SUCCESS;
}

STATIC EDKII_PLATFORM_LOGO_PROTOCOL  mLogo = { GetImage };

STATIC
VOID
Checksum (
  IN OUT UINT8  *Bytes,
  IN     UINTN  Length,
  IN OUT UINT8  *Sum
  )
{
  *Sum = 0;
  *Sum = CalculateCheckSum8 (Bytes, Length);
}

STATIC
VOID
Stamp (
  IN OUT EFI_ACPI_DESCRIPTION_HEADER        *Table,
  IN     CONST EFI_ACPI_DESCRIPTION_HEADER  *From
  )
{
  CopyMem (Table->OemId, From->OemId, sizeof (Table->OemId));
  CopyMem (&Table->OemTableId, &From->OemTableId, sizeof (Table->OemTableId));
  Checksum ((UINT8 *)Table, Table->Length, &Table->Checksum);
}

/**
  After ReadyToBoot, by when BGRT and FPDT are installed.
**/
STATIC
VOID
EFIAPI
StampOemId (
  IN EFI_EVENT  Event,
  IN VOID       *Context
  )
{
  EFI_ACPI_6_5_ROOT_SYSTEM_DESCRIPTION_POINTER  *Rsdp;
  EFI_ACPI_DESCRIPTION_HEADER                   *Xsdt;
  EFI_ACPI_DESCRIPTION_HEADER                   *Table;
  EFI_ACPI_DESCRIPTION_HEADER                   *Fadt;
  UINT64                                        *Entries;
  UINTN                                         Count;
  UINTN                                         Index;

  if (EFI_ERROR (EfiGetSystemConfigurationTable (&gEfiAcpiTableGuid, (VOID **)&Rsdp)) || (Rsdp->XsdtAddress == 0)) {
    return;
  }

  Xsdt    = (EFI_ACPI_DESCRIPTION_HEADER *)(UINTN)Rsdp->XsdtAddress;
  Entries = (UINT64 *)(Xsdt + 1);
  Count   = (Xsdt->Length - sizeof (*Xsdt)) / sizeof (UINT64);
  Fadt    = NULL;
  for (Index = 0; Index < Count; Index++) {
    Table = (EFI_ACPI_DESCRIPTION_HEADER *)(UINTN)ReadUnaligned64 (&Entries[Index]);
    if (Table->Signature == SIGNATURE_32 ('F', 'A', 'C', 'P')) {
      Fadt = Table;
    }
  }

  if (Fadt == NULL) {
    return;
  }

  for (Index = 0; Index < Count; Index++) {
    Table = (EFI_ACPI_DESCRIPTION_HEADER *)(UINTN)ReadUnaligned64 (&Entries[Index]);
    if ((Table->Signature == SIGNATURE_32 ('B', 'G', 'R', 'T')) || (Table->Signature == SIGNATURE_32 ('F', 'P', 'D', 'T'))) {
      Stamp (Table, Fadt);
    }
  }

  Stamp (Xsdt, Fadt);
  CopyMem (Rsdp->OemId, Fadt->OemId, sizeof (Rsdp->OemId));
  Checksum ((UINT8 *)Rsdp, 20, &Rsdp->Checksum);
  Checksum ((UINT8 *)Rsdp, Rsdp->Length, &Rsdp->ExtendedChecksum);
}

EFI_STATUS
EFIAPI
NotvmLaptopDxeEntryPoint (
  IN EFI_HANDLE        ImageHandle,
  IN EFI_SYSTEM_TABLE  *SystemTable
  )
{
  EFI_STATUS  Status;
  EFI_EVENT   Event;

  Status = gBS->CreateEventEx (
                  EVT_NOTIFY_SIGNAL,
                  TPL_CALLBACK,
                  StampOemId,
                  NULL,
                  &gEfiEventAfterReadyToBootGuid,
                  &Event
                  );
  ASSERT_EFI_ERROR (Status);

  return gBS->InstallMultipleProtocolInterfaces (&ImageHandle, &gEdkiiPlatformLogoProtocolGuid, &mLogo, NULL);
}
