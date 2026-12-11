/* The TPM 2.0 register window (TPM_BASE in boot.rs), included only when the VM has a TPM. */
DefinitionBlock ("", "SSDT", 2, "LENOVO", "TP-N3H  ", 0x00000001)
{
    Scope (\_SB)
    {
        Device (TPM0)
        {
            Name (_HID, "MSFT0101")
            Name (_CID, "MSFT0101")
            Name (_UID, One)
            Name (_STA, 0x0F)
            Name (_CRS, ResourceTemplate ()
            {
                Memory32Fixed (ReadWrite, 0x90040000, 0x00001000)
            })
        }
    }
}
