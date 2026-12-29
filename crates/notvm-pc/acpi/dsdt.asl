/*
 * The DSDT of the x86-64 PC: what cannot be found by asking the hardware. The addresses, ports and
 * lines here are those of src/map.rs and src/power.rs, and tests/tables.rs holds them to it.
 * scripts/build-pc-dsdt.sh makes dsdt.aml from it.
 *
 * The power button is ACPI's fixed one, which the FADT describes; there is none to declare here.
 */
DefinitionBlock ("", "DSDT", 2, "NOTVM ", "NOTVMPC ", 1)
{
    Scope (\_SB)
    {
        /* The one processor, with the UID that the MADT gives it. */
        Device (CPU0)
        {
            Name (_HID, "ACPI0007")
            Name (_UID, 0)
        }

        /* The PCI bus. Its configuration space is where the MCFG says, its functions' first interrupt
           pins on lines of their own. */
        Device (PCI0)
        {
            Name (_HID, EisaId ("PNP0A08"))
            Name (_CID, EisaId ("PNP0A03"))
            Name (_UID, 0)
            Name (_BBN, 0)
            Name (_CRS, ResourceTemplate ()
            {
                WordBusNumber (ResourceProducer, MinFixed, MaxFixed, PosDecode,
                    0x0000, 0x0000, 0x0000, 0x0000, 0x0001)
                IO (Decode16, 0x0CF8, 0x0CF8, 0x01, 0x08)
                WordIO (ResourceProducer, MinFixed, MaxFixed, PosDecode, EntireRange,
                    0x0000, 0x1000, 0xFFFF, 0x0000, 0xF000)
                DWordMemory (ResourceProducer, PosDecode, MinFixed, MaxFixed, NonCacheable, ReadWrite,
                    0x00000000, 0xC0000000, 0xDFFFFFFF, 0x00000000, 0x20000000)
            })
            Name (_PRT, Package ()
            {
                Package () {0x0001FFFF, 0, 0, 16},
                Package () {0x0002FFFF, 0, 0, 17},
                Package () {0x0003FFFF, 0, 0, 18},
                Package () {0x0004FFFF, 0, 0, 19},
                Package () {0x0005FFFF, 0, 0, 20},
                Package () {0x0006FFFF, 0, 0, 21},
                Package () {0x0007FFFF, 0, 0, 22},
                Package () {0x0008FFFF, 0, 0, 23}
            })
        }

        Device (COM1)
        {
            Name (_HID, EisaId ("PNP0501"))
            Name (_UID, 1)
            Name (_CRS, ResourceTemplate ()
            {
                IO (Decode16, 0x03F8, 0x03F8, 0x01, 0x08)
                IRQNoFlags () {4}
            })
        }

        /* The CMOS clock, without its alarm interrupt. */
        Device (RTC0)
        {
            Name (_HID, EisaId ("PNP0B00"))
            Name (_CRS, ResourceTemplate ()
            {
                IO (Decode16, 0x0070, 0x0070, 0x01, 0x02)
            })
        }
    }

    /* Off: the SLP_TYP to write into the PM1 control register. */
    Name (\_S5, Package () { 5, 5, 0, 0 })
}
