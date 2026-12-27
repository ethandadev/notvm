/** @file
  notvm platform PEI library.

  Derived from ArmVirtPkg's KvmtoolPlatformPeiLib (BSD-2-Clause-Patent,
  Copyright (c) 2020 - 2026, ARM Limited). Differences: the console is the PL011
  found in the device tree (not an ns16550), published in the HOB format the
  FdtPL011SerialPortLib / DebugLibFdtPL011Uart libraries consume.

  SPDX-License-Identifier: BSD-2-Clause-Patent
**/

#include <PiPei.h>

#include <Guid/EarlyPL011BaseAddress.h>
#include <Guid/FdtHob.h>

#include <Library/ArmCcaInitPeiLib.h>
#include <Library/ArmLib.h>
#include <Library/BaseMemoryLib.h>
#include <Library/MemoryAllocationLib.h>
#include <Library/DebugLib.h>
#include <Library/FdtLib.h>
#include <Library/FdtSerialPortAddressLib.h>
#include <Library/HobLib.h>
#include <Library/PcdLib.h>
#include <Library/PeiServicesLib.h>

EFI_STATUS
EFIAPI
PlatformPeim (
  VOID
  )
{
  RETURN_STATUS             RetStatus;
  EFI_STATUS                Status;
  VOID                      *Base;
  VOID                      *NewBase;
  UINTN                     FdtSize;
  UINTN                     FdtPages;
  UINT64                    *FdtHobData;
  EARLY_PL011_BASE_ADDRESS  *UartHobData;
  FDT_SERIAL_PORTS          Ports;

  // At EL2 (nested virtualization) EDK2 has interrupts sent there with HCR_EL2.TGE alone, which the architecture says
  // is enough. Hypervisor.framework delivers them only when they are asked for by name.
  if (ArmReadCurrentEL () == AARCH64_EL2) {
    ArmWriteHcr (ArmReadHcr () | ARM_HCR_FMO | ARM_HCR_IMO | ARM_HCR_AMO);
    ArmInstructionSynchronizationBarrier ();
  }

  Base = (VOID *)(UINTN)PcdGet64 (PcdDeviceTreeInitialBaseAddress);
  if ((Base == NULL) || (FdtCheckHeader (Base) != 0)) {
    ASSERT (0);
    return EFI_INVALID_PARAMETER;
  }

  FdtSize  = FdtTotalSize (Base) + PcdGet32 (PcdDeviceTreeAllocationPadding);
  FdtPages = EFI_SIZE_TO_PAGES (FdtSize);
  NewBase  = AllocatePages (FdtPages);
  if (NewBase == NULL) {
    ASSERT (0);
    return EFI_OUT_OF_RESOURCES;
  }

  FdtOpenInto (Base, NewBase, EFI_PAGES_TO_SIZE (FdtPages));

  FdtHobData = BuildGuidHob (&gFdtHobGuid, sizeof (*FdtHobData));
  if (FdtHobData == NULL) {
    ASSERT (0);
    return EFI_OUT_OF_RESOURCES;
  }

  *FdtHobData = (UINTN)NewBase;

  UartHobData = BuildGuidHob (&gEarlyPL011BaseAddressGuid, sizeof (*UartHobData));
  if (UartHobData == NULL) {
    ASSERT (0);
    return EFI_OUT_OF_RESOURCES;
  }

  SetMem (UartHobData, sizeof (*UartHobData), 0);
  Status = FdtSerialGetPorts (Base, "arm,pl011", &Ports);
  if (!EFI_ERROR (Status) && (Ports.NumberOfPorts >= 1)) {
    UartHobData->ConsoleAddress = Ports.BaseAddress[0];
    UartHobData->DebugAddress   = Ports.BaseAddress[0];
  }

  BuildFvHob (PcdGet64 (PcdFvBaseAddress), PcdGet32 (PcdFvSize));

  RetStatus = ArmCcaInitialiseHobs ();
  if (RETURN_ERROR (RetStatus)) {
    ASSERT (0);
    return (EFI_STATUS)RetStatus;
  }

  return EFI_SUCCESS;
}
