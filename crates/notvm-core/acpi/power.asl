/* What a machine shows of its power from hardware 1.1 on, beside the DSDT, which the machines from before keep as it
 * is: the battery's extended information, with its cycle count and what it still holds, and the platform's answer to
 * an operating system that asks whether the processors have performance controls (_CPC, made in acpi.rs). */
DefinitionBlock ("", "SSDT", 2, "LENOVO", "TP-N3H  ", 0x00000002)
{
    External (\_SB.ADP1, DeviceObj)
    External (\_SB.BAT0, DeviceObj)
    External (\_SB.BAT0._BIF, MethodObj)

    Scope (\_SB)
    {
        /* Of what is asked for only the processor performance controls (CPPC, bits 5 and 6, with registers anywhere, bit 14) are had. */
        Method (_OSC, 4, Serialized)
        {
            CreateDWordField (Arg3, Zero, CDW1)
            If (Arg0 == ToUUID ("0811B06E-4A27-44F9-8D60-3CBBC22E7B48"))
            {
                CreateDWordField (Arg3, 4, CDW2)
                CDW2 &= 0x4060
                Return (Arg3)
            }
            CDW1 |= 4
            Return (Arg3)
        }

        /* The two words after the DSDT's PWRR. */
        OperationRegion (PWRX, SystemMemory, 0x90010020, 0x08)
        Field (PWRX, DWordAcc, NoLock, Preserve)
        {
            CYCL, 32, FCAP, 32
        }

        /* A second generic event device, for the adapter going in or out (POWER_CHANGE_SPI in boot.rs). */
        Device (GED1)
        {
            Name (_HID, "ACPI0013")
            Name (_UID, One)
            Name (_CRS, ResourceTemplate ()
            {
                Interrupt (ResourceConsumer, Edge, ActiveHigh, Exclusive, ,, ) { 44 }
            })
            Method (_EVT, 1, Serialized)
            {
                If (Arg0 == 44)
                {
                    Notify (\_SB.ADP1, 0x80)
                    /* A machine carried on from a suspend may hold another full capacity: _BIX again. */
                    Notify (\_SB.BAT0, 0x81)
                    Notify (\_SB.BAT0, 0x80)
                }
            }
        }
    }

    Scope (\_SB.BAT0)
    {
        /* _BIF's figures, with what the Mac's battery has been through. */
        Method (_BIX, 0, Serialized)
        {
            Local0 = _BIF ()
            Name (BPKX, Package ()
            {
                /* Revision 1; unit, design and last full capacity; rechargeable; design voltage; warning and low. */
                One, Zero, Zero, Zero, One, Zero, Zero, Zero,
                /* Cycle count; accuracy of 95%; sampling and averaging times unknown. */
                Zero, 95000, 0xFFFFFFFF, 0xFFFFFFFF, 0xFFFFFFFF, 0xFFFFFFFF,
                /* Granularities; model, serial, type and maker; not swappable. */
                Zero, Zero, "", "", "", "", Zero
            })
            BPKX [1] = DerefOf (Local0 [0])
            BPKX [2] = DerefOf (Local0 [1])
            BPKX [3] = FCAP
            BPKX [5] = DerefOf (Local0 [4])
            BPKX [6] = DerefOf (Local0 [5])
            BPKX [7] = DerefOf (Local0 [6])
            BPKX [8] = CYCL
            BPKX [14] = DerefOf (Local0 [7])
            BPKX [15] = DerefOf (Local0 [8])
            BPKX [16] = DerefOf (Local0 [9])
            BPKX [17] = DerefOf (Local0 [10])
            BPKX [18] = DerefOf (Local0 [11])
            BPKX [19] = DerefOf (Local0 [12])
            Return (BPKX)
        }
    }
}
