/** @file
  notvm virtual memory map.

  Mirrors crates/notvm-core/src/boot.rs. Everything the firmware touches before
  DXE has built the real memory map must be listed here.

  SPDX-License-Identifier: Apache-2.0 OR MIT
**/

#include <Base.h>
#include <Library/ArmLib.h>
#include <Library/DebugLib.h>
#include <Library/MemoryAllocationLib.h>

// Device window 1: GIC distributor/redistributors, UART, RTC, PCIe I/O and ECAM.
#define NOTVM_DEVICE_BASE  0x200000000ULL
#define NOTVM_DEVICE_SIZE  0x100000000ULL
// Device window 2: PCI MMIO (32-bit BARs).
#define NOTVM_PCI_MMIO_BASE  0xA0000000ULL
#define NOTVM_PCI_MMIO_SIZE  0x40000000ULL

// Device window 0: low platform devices (the PL031 RTC at 0x9000_0000, the TPM at 0x9004_0000).
#define NOTVM_LOW_DEVICE_BASE  0x90000000ULL
#define NOTVM_LOW_DEVICE_SIZE  0x00050000ULL

// The NOR flash holding the UEFI variables.
#define NOTVM_NVRAM_BASE  0x04000000ULL
#define NOTVM_NVRAM_SIZE  0x00100000ULL

#define MAX_VIRTUAL_MEMORY_MAP_DESCRIPTORS  7

VOID
ArmVirtGetMemoryMap (
  OUT ARM_MEMORY_REGION_DESCRIPTOR  **VirtualMemoryMap
  )
{
  ARM_MEMORY_REGION_DESCRIPTOR  *Table;
  UINTN                         Idx;

  ASSERT (VirtualMemoryMap != NULL);

  Table = (ARM_MEMORY_REGION_DESCRIPTOR *)AllocatePages (
                                            EFI_SIZE_TO_PAGES (
                                              sizeof (ARM_MEMORY_REGION_DESCRIPTOR) *
                                              MAX_VIRTUAL_MEMORY_MAP_DESCRIPTORS
                                              )
                                            );
  if (Table == NULL) {
    DEBUG ((DEBUG_ERROR, "%a: Error: Failed to allocate pages\n", __func__));
    return;
  }

  Idx = 0;

  // System DRAM
  Table[Idx].PhysicalBase = PcdGet64 (PcdSystemMemoryBase);
  Table[Idx].VirtualBase  = Table[Idx].PhysicalBase;
  Table[Idx].Length       = PcdGet64 (PcdSystemMemorySize);
  Table[Idx].Attributes   = ARM_MEMORY_REGION_ATTRIBUTE_WRITE_BACK;

  // Platform devices
  Table[++Idx].PhysicalBase = NOTVM_DEVICE_BASE;
  Table[Idx].VirtualBase    = NOTVM_DEVICE_BASE;
  Table[Idx].Length         = NOTVM_DEVICE_SIZE;
  Table[Idx].Attributes     = ARM_MEMORY_REGION_ATTRIBUTE_DEVICE;

  // Low platform devices
  Table[++Idx].PhysicalBase = NOTVM_LOW_DEVICE_BASE;
  Table[Idx].VirtualBase    = NOTVM_LOW_DEVICE_BASE;
  Table[Idx].Length         = NOTVM_LOW_DEVICE_SIZE;
  Table[Idx].Attributes     = ARM_MEMORY_REGION_ATTRIBUTE_DEVICE;

  // UEFI variable flash
  Table[++Idx].PhysicalBase = NOTVM_NVRAM_BASE;
  Table[Idx].VirtualBase    = NOTVM_NVRAM_BASE;
  Table[Idx].Length         = NOTVM_NVRAM_SIZE;
  Table[Idx].Attributes     = ARM_MEMORY_REGION_ATTRIBUTE_DEVICE;

  // PCI MMIO window
  Table[++Idx].PhysicalBase = NOTVM_PCI_MMIO_BASE;
  Table[Idx].VirtualBase    = NOTVM_PCI_MMIO_BASE;
  Table[Idx].Length         = NOTVM_PCI_MMIO_SIZE;
  Table[Idx].Attributes     = ARM_MEMORY_REGION_ATTRIBUTE_DEVICE;

  // The FV region as normal executable memory
  Table[++Idx].PhysicalBase = PcdGet64 (PcdFvBaseAddress);
  Table[Idx].VirtualBase    = Table[Idx].PhysicalBase;
  Table[Idx].Length         = FixedPcdGet32 (PcdFvSize);
  Table[Idx].Attributes     = ARM_MEMORY_REGION_ATTRIBUTE_WRITE_BACK;

  // End of table
  Table[++Idx].PhysicalBase = 0;
  Table[Idx].VirtualBase    = 0;
  Table[Idx].Length         = 0;
  Table[Idx].Attributes     = (ARM_MEMORY_REGION_ATTRIBUTES)0;

  ASSERT ((Idx + 1) <= MAX_VIRTUAL_MEMORY_MAP_DESCRIPTORS);

  *VirtualMemoryMap = Table;
}
