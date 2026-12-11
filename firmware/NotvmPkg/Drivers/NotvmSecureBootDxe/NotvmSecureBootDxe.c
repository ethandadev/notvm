/** @file
  With "notvm,secure-boot" in /chosen and no platform key yet, enrolls the keys built into the firmware, which
  turns Secure Boot on, and restarts. From then on the variable store holds them.

  SPDX-License-Identifier: Apache-2.0 OR MIT
**/
#include <PiDxe.h>
#include <Guid/AuthenticatedVariableFormat.h>
#include <Guid/ImageAuthentication.h>
#include <UefiSecureBoot.h>
#include <Library/DebugLib.h>
#include <Library/DxeServicesLib.h>
#include <Library/MemoryAllocationLib.h>
#include <Library/SecureBootVariableLib.h>
#include <Library/UefiBootServicesTableLib.h>
#include <Library/UefiRuntimeServicesTableLib.h>
#include <Protocol/FdtClient.h>

typedef struct {
  CHAR16      *Name;
  EFI_GUID    *Namespace;
  EFI_GUID    File;
} KEY_VARIABLE;

// The platform key goes last: enrolling it ends setup mode, after which the others need signatures.
STATIC KEY_VARIABLE  mKeys[] = {
  { EFI_IMAGE_SECURITY_DATABASE,         &gEfiImageSecurityDatabaseGuid, { 0x7a1c0d01, 0x1f3e, 0x4b8a, { 0x9c, 0x21, 0x5d, 0x0e, 0x6f, 0x4a, 0x2b, 0x01 }
    }
  },
  { EFI_IMAGE_SECURITY_DATABASE1,        &gEfiImageSecurityDatabaseGuid, { 0x7a1c0d02, 0x1f3e, 0x4b8a, { 0x9c, 0x21, 0x5d, 0x0e, 0x6f, 0x4a, 0x2b, 0x02 }
    }
  },
  { EFI_KEY_EXCHANGE_KEY_NAME,           &gEfiGlobalVariableGuid,        { 0x7a1c0d03, 0x1f3e, 0x4b8a, { 0x9c, 0x21, 0x5d, 0x0e, 0x6f, 0x4a, 0x2b, 0x03 }
    }
  },
  { EFI_PLATFORM_KEY_NAME,               &gEfiGlobalVariableGuid,        { 0x7a1c0d04, 0x1f3e, 0x4b8a, { 0x9c, 0x21, 0x5d, 0x0e, 0x6f, 0x4a, 0x2b, 0x04 }
    }
  },
};

STATIC
EFI_STATUS
Enroll (
  VOID
  )
{
  EFI_STATUS  Status;
  UINTN       Index;
  UINTN       Size;
  VOID        *Data;

  Status = SetSecureBootMode (CUSTOM_SECURE_BOOT_MODE);
  for (Index = 0; !EFI_ERROR (Status) && Index < ARRAY_SIZE (mKeys); Index++) {
    Data   = NULL;
    Status = GetSectionFromAnyFv (&mKeys[Index].File, EFI_SECTION_RAW, 0, &Data, &Size);
    if (!EFI_ERROR (Status)) {
      Status = EnrollFromInput (mKeys[Index].Name, mKeys[Index].Namespace, Size, Data);
      FreePool (Data);
    }

    if (EFI_ERROR (Status)) {
      DEBUG ((DEBUG_ERROR, "NotvmSecureBootDxe: cannot enroll %s: %r\n", mKeys[Index].Name, Status));
    }
  }

  SetSecureBootMode (STANDARD_SECURE_BOOT_MODE);
  return Status;
}

EFI_STATUS
EFIAPI
NotvmSecureBootDxeEntryPoint (
  IN EFI_HANDLE        ImageHandle,
  IN EFI_SYSTEM_TABLE  *SystemTable
  )
{
  FDT_CLIENT_PROTOCOL  *Fdt;
  CONST VOID           *Property;
  UINT32               PropertySize;
  UINT8                SetupMode;
  UINTN                Size;
  INT32                Chosen;

  if (EFI_ERROR (gBS->LocateProtocol (&gFdtClientProtocolGuid, NULL, (VOID **)&Fdt)) ||
      EFI_ERROR (Fdt->GetOrInsertChosenNode (Fdt, &Chosen)) ||
      EFI_ERROR (Fdt->GetNodeProperty (Fdt, Chosen, "notvm,secure-boot", &Property, &PropertySize)))
  {
    return EFI_UNSUPPORTED;
  }

  Size = sizeof (SetupMode);
  if (EFI_ERROR (gRT->GetVariable (EFI_SETUP_MODE_NAME, &gEfiGlobalVariableGuid, NULL, &Size, &SetupMode)) ||
      (SetupMode != SETUP_MODE))
  {
    return EFI_UNSUPPORTED;
  }

  if (!EFI_ERROR (Enroll ())) {
    // SecureBoot takes its new value at the next start.
    gRT->ResetSystem (EfiResetCold, EFI_SUCCESS, 0, NULL);
  }

  return EFI_UNSUPPORTED;
}
