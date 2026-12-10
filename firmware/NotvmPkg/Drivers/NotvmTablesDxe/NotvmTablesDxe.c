/** @file
  NotvmTablesDxe: installs the ACPI tables and SMBIOS 3 entry point that the notvm
  VMM provides in a "table pack" in guest RAM.

  The pack's address comes from the device tree node compatible with "notvm,tables".
  The format is documented in crates/notvm-core/src/tablepack.rs.

  SPDX-License-Identifier: Apache-2.0 OR MIT
**/

#include <Uefi.h>

#include <Guid/EventGroup.h>
#include <Guid/SmBios.h>

#include <Library/BaseLib.h>
#include <Library/BaseMemoryLib.h>
#include <Library/DebugLib.h>
#include <Library/UefiBootManagerLib.h>
#include <Library/UefiBootServicesTableLib.h>

#include <Protocol/AcpiTable.h>
#include <Protocol/FdtClient.h>

#define PACK_MAGIC       SIGNATURE_32 ('N', 'V', 'T', 'B')
#define PACK_VERSION     1
#define PACK_KIND_ACPI   1
#define PACK_KIND_SMBIOS3  2
#define PACK_KIND_FIRMWARE_ID  3

#pragma pack(1)
typedef struct {
  UINT32    Magic;
  UINT32    Version;
  UINT32    Count;
  UINT32    Size;
} PACK_HEADER;

typedef struct {
  UINT32    Kind;
  UINT32    Offset;
  UINT32    Length;
} PACK_ENTRY;
#pragma pack()

STATIC CONST UINT8  *mFirmwareId;
STATIC UINT32       mFirmwareIdLength;

/**
  Present the profile's firmware vendor in the EFI system table (the OS logs it), instead of "EDK II".

  Runs at ReadyToBoot because BdsDxe fills these fields from build-time PCDs before that.
  The payload is a UINT32 FirmwareRevision followed by a NUL-terminated CHAR16 vendor name.
**/
STATIC
VOID
EFIAPI
SetFirmwareIdentity (
  IN EFI_EVENT  Event,
  IN VOID       *Context
  )
{
  EFI_STATUS  Status;
  CHAR16      *Vendor;
  UINTN       Chars;

  Chars = (mFirmwareIdLength - sizeof (UINT32)) / sizeof (CHAR16);

  //
  // Runtime memory: the DXE core converts this pointer at SetVirtualAddressMap().
  //
  Status = gBS->AllocatePool (EfiRuntimeServicesData, Chars * sizeof (CHAR16), (VOID **)&Vendor);
  if (EFI_ERROR (Status)) {
    return;
  }

  CopyMem (Vendor, mFirmwareId + sizeof (UINT32), Chars * sizeof (CHAR16));
  Vendor[Chars - 1] = L'\0';

  gST->FirmwareVendor   = Vendor;
  gST->FirmwareRevision = ReadUnaligned32 ((CONST UINT32 *)mFirmwareId);
  gST->Hdr.CRC32        = 0;
  gBS->CalculateCrc32 (gST, gST->Hdr.HeaderSize, &gST->Hdr.CRC32);
  gBS->CloseEvent (Event);
}

/**
  Delete the "UEFI Shell" boot option. ArmPkg's boot manager library registers it even though this firmware does
  not include the Shell, and the OS lists boot options.

  Runs at ReadyToBoot, after the options have been registered.
**/
STATIC
VOID
EFIAPI
RemoveShellBootOption (
  IN EFI_EVENT  Event,
  IN VOID       *Context
  )
{
  EFI_BOOT_MANAGER_LOAD_OPTION  *Options;
  UINTN                         Count;
  UINTN                         Index;

  Options = EfiBootManagerGetLoadOptions (&Count, LoadOptionTypeBoot);
  for (Index = 0; Index < Count; Index++) {
    if (StrCmp (Options[Index].Description, L"UEFI Shell") == 0) {
      EfiBootManagerDeleteLoadOptionVariable (Options[Index].OptionNumber, LoadOptionTypeBoot);
    }
  }

  EfiBootManagerFreeLoadOptions (Options, Count);
  gBS->CloseEvent (Event);
}

EFI_STATUS
EFIAPI
NotvmTablesDxeEntryPoint (
  IN EFI_HANDLE        ImageHandle,
  IN EFI_SYSTEM_TABLE  *SystemTable
  )
{
  EFI_STATUS                Status;
  FDT_CLIENT_PROTOCOL       *FdtClient;
  EFI_ACPI_TABLE_PROTOCOL   *AcpiTable;
  CONST UINT64              *Reg;
  UINTN                     AddressCells;
  UINTN                     SizeCells;
  UINT32                    RegSize;
  EFI_PHYSICAL_ADDRESS      Base;
  UINT64                    Size;
  UINTN                     Pages;
  PACK_HEADER               *Header;
  PACK_ENTRY                *Entry;
  UINT32                    Index;
  UINTN                     TableKey;
  EFI_EVENT                 Event;

  Status = gBS->CreateEventEx (
                  EVT_NOTIFY_SIGNAL,
                  TPL_CALLBACK,
                  RemoveShellBootOption,
                  NULL,
                  &gEfiEventReadyToBootGuid,
                  &Event
                  );
  ASSERT_EFI_ERROR (Status);

  Status = gBS->LocateProtocol (&gFdtClientProtocolGuid, NULL, (VOID **)&FdtClient);
  ASSERT_EFI_ERROR (Status);

  Status = FdtClient->FindCompatibleNodeReg (
                        FdtClient,
                        "notvm,tables",
                        (CONST VOID **)&Reg,
                        &AddressCells,
                        &SizeCells,
                        &RegSize
                        );
  if (EFI_ERROR (Status)) {
    DEBUG ((DEBUG_WARN, "%a: no 'notvm,tables' node; no ACPI/SMBIOS published\n", __func__));
    return EFI_SUCCESS;
  }

  if ((AddressCells != 2) || (SizeCells != 2) || (RegSize < 4 * sizeof (UINT32))) {
    DEBUG ((DEBUG_ERROR, "%a: unexpected 'reg' layout\n", __func__));
    return EFI_SUCCESS;
  }

  Base  = SwapBytes64 (Reg[0]);
  Size  = SwapBytes64 (Reg[1]);
  Pages = EFI_SIZE_TO_PAGES ((UINTN)Size);

  //
  // Keep the pack (and the SMBIOS table inside it) alive for the OS.
  //
  Status = gBS->AllocatePages (AllocateAddress, EfiACPIReclaimMemory, Pages, &Base);
  if (EFI_ERROR (Status)) {
    DEBUG ((DEBUG_ERROR, "%a: cannot reserve table pack at 0x%lx: %r\n", __func__, Base, Status));
    return EFI_SUCCESS;
  }

  Header = (PACK_HEADER *)(UINTN)Base;
  if ((Header->Magic != PACK_MAGIC) || (Header->Version != PACK_VERSION) || (Header->Size > Size)) {
    DEBUG ((DEBUG_ERROR, "%a: bad table pack header at 0x%lx\n", __func__, Base));
    return EFI_SUCCESS;
  }

  Status = gBS->LocateProtocol (&gEfiAcpiTableProtocolGuid, NULL, (VOID **)&AcpiTable);
  ASSERT_EFI_ERROR (Status);

  Entry = (PACK_ENTRY *)(Header + 1);
  for (Index = 0; Index < Header->Count; Index++, Entry++) {
    if (((UINT64)Entry->Offset + Entry->Length) > Header->Size) {
      DEBUG ((DEBUG_ERROR, "%a: entry %u is out of bounds\n", __func__, Index));
      continue;
    }

    if (Entry->Kind == PACK_KIND_ACPI) {
      Status = AcpiTable->InstallAcpiTable (
                            AcpiTable,
                            (VOID *)(UINTN)(Base + Entry->Offset),
                            Entry->Length,
                            &TableKey
                            );
      DEBUG ((DEBUG_INFO, "%a: ACPI table %.4a: %r\n", __func__, (CHAR8 *)(UINTN)(Base + Entry->Offset), Status));
    } else if (Entry->Kind == PACK_KIND_FIRMWARE_ID) {
      if ((Entry->Length < sizeof (UINT32) + sizeof (CHAR16)) || ((Entry->Length % sizeof (CHAR16)) != 0)) {
        DEBUG ((DEBUG_ERROR, "%a: bad firmware identity entry\n", __func__));
        continue;
      }

      mFirmwareId       = (CONST UINT8 *)(UINTN)(Base + Entry->Offset);
      mFirmwareIdLength = Entry->Length;
      Status            = gBS->CreateEventEx (
                                 EVT_NOTIFY_SIGNAL,
                                 TPL_CALLBACK,
                                 SetFirmwareIdentity,
                                 NULL,
                                 &gEfiEventReadyToBootGuid,
                                 &Event
                                 );
      DEBUG ((DEBUG_INFO, "%a: firmware identity at ReadyToBoot: %r\n", __func__, Status));
    } else if (Entry->Kind == PACK_KIND_SMBIOS3) {
      Status = gBS->InstallConfigurationTable (&gEfiSmbios3TableGuid, (VOID *)(UINTN)(Base + Entry->Offset));
      DEBUG ((DEBUG_INFO, "%a: SMBIOS 3 entry point: %r\n", __func__, Status));
    }
  }

  return EFI_SUCCESS;
}
