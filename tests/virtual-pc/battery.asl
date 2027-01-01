DefinitionBlock ("battery.aml", "SSDT", 2, "MSTEST", "BATTERY", 1)
{
    Scope (\_SB)
    {
        Device (BAT0)
        {
            Name (_HID, EisaId ("PNP0C0A"))
            Name (_UID, One)
            Name (_PCL, Package () { \_SB })
            Method (_STA) { Return (0x1F) }
            Method (_BIF) { Return (Package () { 0, 50000, 30000, 1, 11400, 5000, 1500, 10, 10, "TEST", "123", "LION", "ACME" }) }
            Method (_BIX) { Return (Package () { 0, 0, 50000, 30000, 1, 11400, 5000, 1500, 321, 95000, 1000, 1000, 1000, 1000, 10, 10, "TEST", "123", "LION", "ACME" }) }
            Method (_BST) { Return (Package () { 1, 10000, 24000, 11800 }) }
        }
        Device (AC0)
        {
            Name (_HID, "ACPI0003")
            Name (_PCL, Package () { \_SB })
            Method (_STA) { Return (0x0F) }
            Method (_PSR) { Return (0) }
        }
    }
}
