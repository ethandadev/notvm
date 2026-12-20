/* notvm DSDT: platform devices for the fixed memory map in boot.rs.
 *
 * The battery's numbers and names are macros so that the laptop profiles (crates/notvm-core/src/laptops.rs) each get
 * a DSDT of their own (in mWh, as a real laptop's battery is; the one every other machine has says mAh): scripts/build-dsdt.sh compiles this file once as it is (dsdt.aml, every machine without a
 * profile) and once per `-D BATTERY_<NAME>`. The values of a profile are the ones in its entry in laptops.rs, which a
 * test checks against the compiled bytes. */
#ifdef BATTERY_THINKPAD_X1_CARBON_11
#define BAT_UNIT Zero
#define BAT_WARN 2850
#define BAT_LOW 1140
#define BAT_DESIGN 57000
#define BAT_FULL 55290
#define BAT_MV 11520
#define BAT_SERIAL "3647"
#define BAT_MODEL "02DL029"
#define BAT_TYPE "LION"
#define BAT_MAKER "LGC"
#endif
#ifdef BATTERY_SURFACE_LAPTOP_7
#define BAT_UNIT Zero
#define BAT_WARN 2700
#define BAT_LOW 1080
#define BAT_DESIGN 54000
#define BAT_FULL 52380
#define BAT_MV 11520
#define BAT_SERIAL "0001"
#define BAT_TYPE "Li-ion"
#define BAT_MAKER "Microsoft"
#endif
#ifdef BATTERY_THINKPAD_T14S_GEN_6
#define BAT_UNIT Zero
#define BAT_WARN 2900
#define BAT_LOW 1160
#define BAT_DESIGN 58000
#define BAT_FULL 56260
#define BAT_MV 11520
#define BAT_SERIAL "0001"
#define BAT_TYPE "Li-ion"
#define BAT_MAKER "LGC"
#endif
#ifdef BATTERY_XPS_13_9345
#define BAT_UNIT Zero
#define BAT_WARN 2750
#define BAT_LOW 1100
#define BAT_DESIGN 55000
#define BAT_FULL 53350
#define BAT_MV 11520
#define BAT_SERIAL "0001"
#define BAT_TYPE "Li-ion"
#define BAT_MAKER "DELL"
#endif
#ifndef BAT_MODEL
#define BAT_MODEL "BAT0"
#endif
#ifndef BAT_DESIGN
#define BAT_UNIT One
#define BAT_WARN 2475
#define BAT_LOW 990
#define BAT_DESIGN 49500
#define BAT_FULL 47820
#define BAT_MV 11520
#define BAT_SERIAL "0001"
#define BAT_TYPE "Li-ion"
#define BAT_MAKER "LGC"
#endif
DefinitionBlock ("", "DSDT", 2, "LENOVO", "TP-N3H  ", 0x00000001)
{
    Scope (\_SB)
    {
        Device (COM0)
        {
            Name (_HID, "ARMH0011")
            Name (_UID, Zero)
            Name (_CRS, ResourceTemplate ()
            {
                QWordMemory (ResourceConsumer, PosDecode, MinFixed, MaxFixed, NonCacheable, ReadWrite,
                    0x0000000000000000, 0x0000000201000000, 0x0000000201000FFF, 0x0000000000000000, 0x0000000000001000)
                Interrupt (ResourceConsumer, Level, ActiveHigh, Exclusive) { 33 }
            })
        }

        /* The host's power state, from the VMM (BATTERY_BASE in boot.rs). */
        OperationRegion (PWRR, SystemMemory, 0x90010000, 0x20)
        Field (PWRR, DWordAcc, NoLock, Preserve)
        {
            ACON, 32, STAT, 32, RCAP, 32, RATE, 32, VOLT, 32, PRES, 32,
            TEMP, 32, FANR, 32
        }

        // The power button, reported the way a laptop's is: through the generic event device on interrupt 41.
        Device (PWRB)
        {
            Name (_HID, "PNP0C0C")
        }

        Device (GED0)
        {
            Name (_HID, "ACPI0013")
            Name (_UID, Zero)
            Name (_CRS, ResourceTemplate ()
            {
                Interrupt (ResourceConsumer, Edge, ActiveHigh, Exclusive, ,, ) { 41 }
            })
            Method (_EVT, 1, Serialized)
            {
                If (Arg0 == 41) { Notify (\_SB.PWRB, 0x80) }
            }
        }

        // A laptop has a lid. This one is open whenever the machine can be seen.
        Device (LID0)
        {
            Name (_HID, EisaId ("PNP0C0D"))
            Method (_LID, 0, NotSerialized) { Return (One) }
        }

        Device (ADP1)
        {
            Name (_HID, "ACPI0003")
            Method (_PSR, 0, NotSerialized) { Return (ACON) }
            Method (_PCL, 0, NotSerialized) { Return (Package () { \_SB }) }
        }

        Device (BAT0)
        {
            Name (_HID, EisaId ("PNP0C0A"))
            Name (_UID, One)
            Name (_PCL, Package () { \_SB })
            Method (_STA, 0, NotSerialized)
            {
                If (PRES) { Return (0x1F) }
                Return (0x0F)
            }
            Method (_BIF, 0, NotSerialized)
            {
                Return (Package ()
                {
                    BAT_UNIT, BAT_DESIGN, BAT_FULL, One, BAT_MV, BAT_WARN, BAT_LOW, 100, 50, BAT_MODEL, BAT_SERIAL, BAT_TYPE, BAT_MAKER
                })
            }
            Method (_BST, 0, Serialized)
            {
                Name (BPKG, Package (4) {})
                BPKG [0] = STAT
                BPKG [1] = RATE
                BPKG [2] = RCAP
                BPKG [3] = VOLT
                Return (BPKG)
            }
        }

        // A laptop's fan, with the speeds an ACPI 4.0 one reports. The guest picks the level; it starts at a quiet one.
        Device (FAN0)
        {
            Name (_HID, EisaId ("PNP0C0B"))
            Name (_UID, Zero)
            Name (LEVL, 40)
            Name (_FIF, Package () { Zero, Zero, Zero, Zero })
            // Control value, trip point, RPM, noise, power (mW).
            Name (_FPS, Package ()
            {
                Zero,
                Package () { 0, 0xFFFFFFFF, 0, 0, 0 },
                Package () { 40, 0xFFFFFFFF, 2400, 24, 600 },
                Package () { 70, 0xFFFFFFFF, 3600, 32, 1400 },
                Package () { 100, 0xFFFFFFFF, 5200, 40, 2800 }
            })
            Method (_FSL, 1, NotSerialized) { LEVL = Arg0 }
            Method (_FST, 0, Serialized)
            {
                Name (FSTS, Package () { Zero, Zero, Zero })
                FSTS [1] = LEVL
                /* What the fan is turning at, which follows the load, and faster the higher the level asked for. */
                If (LEVL) { FSTS [2] = FANR + ((LEVL - 40) * 45) }
                Return (FSTS)
            }
        }

        ThermalZone (TZ00)
        {
            Method (_TMP, 0, NotSerialized) { Return (\_SB.TEMP) }
            Method (_CRT, 0, NotSerialized) { Return (3731) }
        }

        Device (PCI0)
        {
            Name (_HID, EisaId ("PNP0A08"))
            Name (_CID, EisaId ("PNP0A03"))
            Name (_SEG, Zero)
            Name (_BBN, Zero)
            Name (_UID, Zero)
            Name (_CCA, One)
            Name (_PRT, Package ()
            {
                Package () { 0x0001FFFF, Zero, Zero, 35 },
                Package () { 0x0002FFFF, Zero, Zero, 36 },
                Package () { 0x0003FFFF, Zero, Zero, 37 },
                Package () { 0x0004FFFF, Zero, Zero, 38 },
                Package () { 0x0005FFFF, Zero, Zero, 39 },
                Package () { 0x0006FFFF, Zero, Zero, 40 },
                Package () { 0x0007FFFF, Zero, Zero, 42 }
            })
            Method (_CRS, 0, Serialized)
            {
                Name (RBUF, ResourceTemplate ()
                {
                    WordBusNumber (ResourceProducer, MinFixed, MaxFixed, PosDecode, 0x0000, 0x0000, 0x000F, 0x0000, 0x0010)
                    DWordMemory (ResourceProducer, PosDecode, MinFixed, MaxFixed, NonCacheable, ReadWrite,
                        0x00000000, 0xA0000000, 0xDFFFFFFF, 0x00000000, 0x40000000)
                    // PCIE_MMIO64_BASE in boot.rs
                    QWordMemory (ResourceProducer, PosDecode, MinFixed, MaxFixed, NonCacheable, ReadWrite,
                        0x0000000000000000, 0x0000000400000000, 0x00000005FFFFFFFF, 0x0000000000000000, 0x0000000200000000)
                    QWordIO (ResourceProducer, MinFixed, MaxFixed, PosDecode, EntireRange,
                        0x0000000000000000, 0x0000000000000000, 0x000000000000FFFF, 0x0000000202000000, 0x0000000000010000,,, , TypeTranslation, DenseTranslation)
                })
                Return (RBUF)
            }
            Method (_OSC, 4, NotSerialized)
            {
                CreateDWordField (Arg3, Zero, CDW1)
                If (Arg0 == ToUUID ("33DB4D5B-1FF7-401C-9657-7441C03DD766"))
                {
                    CreateDWordField (Arg3, 4, CDW2)
                    CreateDWordField (Arg3, 8, CDW3)
                    CDW3 &= 0x0000001D
                    Return (Arg3)
                }
                CDW1 |= 4
                Return (Arg3)
            }
            Device (RES0)
            {
                Name (_HID, "PNP0C02")
                Name (_CRS, ResourceTemplate ()
                {
                    QWordMemory (ResourceConsumer, PosDecode, MinFixed, MaxFixed, NonCacheable, ReadWrite,
                        0x0000000000000000, 0x0000000280000000, 0x0000000280FFFFFF, 0x0000000000000000, 0x0000000001000000)
                })
            }
        }
    }
}
