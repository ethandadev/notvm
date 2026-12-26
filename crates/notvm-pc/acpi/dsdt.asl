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
