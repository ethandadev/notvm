/** @file
  Starts the TPM. This platform has no PEI phase, where EDK2 would do it, so it is done here, ahead of Tcg2Dxe.

  SPDX-License-Identifier: Apache-2.0 OR MIT
**/
#include <PiDxe.h>
#include <Library/DebugLib.h>
#include <Library/PcdLib.h>
#include <Library/Tpm2CommandLib.h>
#include <Library/Tpm2DeviceLib.h>
#include <Library/UefiBootServicesTableLib.h>
#include <Guid/TpmInstance.h>
#include <Protocol/FdtClient.h>

EFI_STATUS
EFIAPI
NotvmTpmDxeEntryPoint (
  IN EFI_HANDLE        ImageHandle,
  IN EFI_SYSTEM_TABLE  *SystemTable
  )
{
  FDT_CLIENT_PROTOCOL  *Fdt;
  EFI_STATUS           Status;
  INT32                Node;
  UINTN                Size;
  UINT32               Supported;
  UINT32               Active;

  Status = gBS->LocateProtocol (&gFdtClientProtocolGuid, NULL, (VOID **)&Fdt);
  if (EFI_ERROR (Status) || EFI_ERROR (Fdt->FindCompatibleNode (Fdt, "tcg,tpm-crb", &Node))) {
    // No TPM: PcdTpmInstanceGuid stays at "none" and the TCG drivers leave.
    return EFI_UNSUPPORTED;
  }

  Status = Tpm2RequestUseTpm ();
  if (!EFI_ERROR (Status)) {
    Status = Tpm2Startup (TPM_SU_CLEAR);
  }

  if (!EFI_ERROR (Status)) {
    Status = Tpm2SelfTest (NO);
  }

  if (EFI_ERROR (Status)) {
    DEBUG ((DEBUG_ERROR, "NotvmTpmDxe: the TPM did not start: %r\n", Status));
    return Status;
  }

  // Measure into the PCR banks the TPM has turned on. Left at zero, nothing at all gets measured.
  Status = Tpm2GetCapabilitySupportedAndActivePcrs (&Supported, &Active);
  if (EFI_ERROR (Status)) {
    return Status;
  }

  Status = PcdSet32S (PcdTpm2HashMask, Active);
  ASSERT_EFI_ERROR (Status);

  Size   = sizeof (gEfiTpmDeviceInstanceTpm20DtpmGuid);
  Status = PcdSetPtrS (PcdTpmInstanceGuid, &Size, &gEfiTpmDeviceInstanceTpm20DtpmGuid);
  ASSERT_EFI_ERROR (Status);
  return Status;
}
