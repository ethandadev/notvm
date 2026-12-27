/** @file
  notvm timer library: the virtual timer at EL1, the physical one at EL2.

  Apple's Hypervisor.framework runs only one of the two at each level. At EL1 the virtual timer is the one it knows
  (the physical timer's registers trap to notvm, which has none). At EL2, which a machine with nested virtualization
  starts in, the virtual timer's registers take a value and never fire, and the physical timer works (measured by
  crates/notvm-hv/examples/el2_timers.rs). The level is asked each time, since runtime services are called at the
  level the operating system went on in.

  SPDX-License-Identifier: MIT
**/

#include <Library/ArmGenericTimerCounterLib.h>
#include <Library/ArmLib.h>

STATIC
BOOLEAN
AtEl2 (
  VOID
  )
{
  return ArmReadCurrentEL () == AARCH64_EL2;
}

VOID
EFIAPI
ArmGenericTimerEnableTimer (
  VOID
  )
{
  ArmGenericTimerSetTimerCtrlReg (ArmGenericTimerGetTimerCtrlReg () | ARM_ARCH_TIMER_ENABLE);
}

VOID
EFIAPI
ArmGenericTimerReenableTimer (
  VOID
  )
{

}

VOID
EFIAPI
ArmGenericTimerDisableTimer (
  VOID
  )
{
  ArmGenericTimerSetTimerCtrlReg (ArmGenericTimerGetTimerCtrlReg () & ~(UINTN)ARM_ARCH_TIMER_ENABLE);
}

VOID
EFIAPI
ArmGenericTimerSetTimerFreq (
  IN   UINTN  FreqInHz
  )
{
  ArmWriteCntFrq (FreqInHz);
}

UINTN
EFIAPI
ArmGenericTimerGetTimerFreq (
  VOID
  )
{
  return ArmReadCntFrq ();
}

UINTN
EFIAPI
ArmGenericTimerGetTimerVal (
  VOID
  )
{
  return AtEl2 () ? ArmReadCntpTval () : ArmReadCntvTval ();
}

VOID
EFIAPI
ArmGenericTimerSetTimerVal (
  IN   UINTN  Value
  )
{
  if (AtEl2 ()) {
    ArmWriteCntpTval (Value);
  } else {
    ArmWriteCntvTval (Value);
  }
}

UINT64
EFIAPI
ArmGenericTimerGetSystemCount (
  VOID
  )
{
  return AtEl2 () ? ArmReadCntPct () : ArmReadCntvCt ();
}

UINTN
EFIAPI
ArmGenericTimerGetTimerCtrlReg (
  VOID
  )
{
  return AtEl2 () ? ArmReadCntpCtl () : ArmReadCntvCtl ();
}

VOID
EFIAPI
ArmGenericTimerSetTimerCtrlReg (
  IN   UINTN  Value
  )
{
  if (AtEl2 ()) {
    ArmWriteCntpCtl (Value);
  } else {
    ArmWriteCntvCtl (Value);
  }
}

UINT64
EFIAPI
ArmGenericTimerGetCompareVal (
  VOID
  )
{
  return AtEl2 () ? ArmReadCntpCval () : ArmReadCntvCval ();
}

VOID
EFIAPI
ArmGenericTimerSetCompareVal (
  IN   UINT64  Value
  )
{
  if (AtEl2 ()) {
    ArmWriteCntpCval (Value);
  } else {
    ArmWriteCntvCval (Value);
  }
}
