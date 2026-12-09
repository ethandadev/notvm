/** @file
  NotvmTablesDxe: installs the ACPI tables and SMBIOS 3 entry point that the notvm
  VMM provides in a "table pack" in guest RAM.

  The pack's address comes from the device tree node compatible with "notvm,tables".
  The format is documented in crates/notvm-core/src/tablepack.rs.

  SPDX-License-Identifier: Apache-2.0 OR MIT
**/

#include <Uefi.h>

#include <Guid/SmBios.h>

#include <Library/BaseLib.h>
#include <Library/DebugLib.h>
#include <Library/UefiBootServicesTableLib.h>

#include <Protocol/AcpiTable.h>
#include <Protocol/FdtClient.h>

#define PACK_MAGIC       SIGNATURE_32 ('N', 'V', 'T', 'B')
#define PACK_VERSION     1
#define PACK_KIND_ACPI   1
#define PACK_KIND_SMBIOS3  2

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
    } else if (Entry->Kind == PACK_KIND_SMBIOS3) {
      Status = gBS->InstallConfigurationTable (&gEfiSmbios3TableGuid, (VOID *)(UINTN)(Base + Entry->Offset));
      DEBUG ((DEBUG_INFO, "%a: SMBIOS 3 entry point: %r\n", __func__, Status));
    }
  }

  return EFI_SUCCESS;
}
