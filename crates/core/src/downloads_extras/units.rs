// Ported from Tinycast, Tinycast/Features/Calculator/Model/CalcUnitCatalog.swift,
// commit ea30b309809b1337a7716c4239a28a119d831fc5, AGPL-3.0-or-later.
// Ported from Tinycast, Tinycast/Features/Calculator/Model/CalcUnits.swift,
// commit ea30b309809b1337a7716c4239a28a119d831fc5, AGPL-3.0-or-later.
// Ported from Tinycast, Tinycast/Features/Calculator/Model/UnitCategory.swift,
// commit ea30b309809b1337a7716c4239a28a119d831fc5, AGPL-3.0-or-later.

use std::collections::HashMap;
use std::sync::LazyLock;

const RECORDS: &str = r#"
length
mm|Millimeters|0.001|mm,millimeter,millimeters,millimetre,millimetres
cm|Centimeters|0.01|cm,centimeter,centimeters,centimetre,centimetres
dm|Decimeters|0.1|dm,decimeter,decimeters,decimetre,decimetres
m|Meters|1.0|m,meter,meters,metre,metres
km|Kilometers|1000.0|km,kilometer,kilometers,kilometre,kilometres
in|Inches|0.0254|in,inch,inches
ft|Feet|0.3048|ft,foot,feet
yd|Yards|0.9144|yd,yard,yards
mi|Miles|1609.344|mi,mile,miles
nmi|Nautical Miles|1852.0|nmi,nauticalmile,nauticalmiles,nautical mile,nautical miles
ly|Light Years|9460730472580800.0|ly,lightyear,lightyears,light year,light years
pc|Parsecs|3.0856775814913673e16|pc,parsec,parsecs
au|Astronomical Units|149597870700.0|au,astronomical unit,astronomical units
fathom|Fathoms|1.8288|fathom,fathoms
furlong|Furlongs|201.168|furlong,furlongs
Å|Ångströms|1e-10|å,angstrom,angstroms,ångström,ångströms
µm|Micrometers|1e-06|µm,μm,um,micron,microns,micrometer,micrometers,micrometre,micrometres
ch|Chains|20.1168|ch,chain,chains
rod|Rods|5.0292|rod,rods
league|Leagues|4828.032|league,leagues
ls|Light Seconds|299792458.0|ls,light second,light seconds,lightsecond,lightseconds
pixels
px|Pixels|1.0|px,pixel,pixels
rem|REM|16.0|rem,rems
em|EM|16.0|em,ems
pixelArea
px²|Square Pixels|1.0|px2
pixelDensity
ppi|Pixels per Inch|39.37007874015748|ppi,px/in,px/inch,px/inches,pixels/inch
px/cm|Pixels per Centimeter|100.0|px/cm
px/mm|Pixels per Millimeter|1000.0|px/mm
px/m|Pixels per Meter|1.0|px/m
weight
mg|Milligrams|1e-06|mg,milligram,milligrams
g|Grams|0.001|g,gram,grams
kg|Kilograms|1.0|kg,kilogram,kilograms,kilo,kilos
oz|Ounces|0.028349523125|oz,ounce,ounces
lb|Pounds|0.45359237|lb,lbs,pound,pounds
t|Tonnes|1000.0|t,ton,tons,tonne,tonnes
ct|Carats|0.0002|ct,carat,carats
ozt|Troy Ounces|0.0311034768|ozt,troy ounce,troy ounces,troy oz
st|Stone|6.35029318|st,stone
short ton|US Tons|907.18474|shortton,uston
long ton|UK Tons|1016.0469088|longton,ukton
gr|Grains|6.479891e-05|grain,grains
dwt|Pennyweights|0.00155517384|dwt,pennyweight,pennyweights
slug|Slugs|14.593902937206364|slug,slugs
Da|Daltons|1.6605390666e-27|Da,dalton,daltons,amu
cwt|Hundredweight|45.359237|cwt,hundredweight
temperature
°C|Celsius|1.0|c,°c,ºc,celsius,centigrade|273.15
°F|Fahrenheit|0.5555555555555556|f,°f,ºf,fahrenheit|255.3722222222222
K|Kelvin|1.0|k,kelvin,kelvins
time
ms|Milliseconds|0.001|ms,millisecond,milliseconds
s|Seconds|1.0|s,sec,secs,second,seconds
min|Minutes|60.0|min,mins,minute,minutes
hr|Hours|3600.0|h,hr,hrs,hour,hours
day|Days|86400.0|d,day,days
week|Weeks|604800.0|wk,week,weeks
mo|Months|2629746.0|mo,month,months
yr|Years|31556952.0|yr,year,years
fortnight|Fortnights|1209600.0|fortnight,fortnights
decade|Decades|315569520.0|decade,decades
century|Centuries|3155695200.0|century,centuries
millennium|Millennia|31556952000.0|millennium,millennia,millenniums
workdays|Workdays|28800.0|workday,workdays,businessday,businessdays
area
mm²|Square Millimeters|1e-06|mm2,sqmm,sq mm,square millimeter,square millimeters,square millimetre,square millimetres
cm²|Square Centimeters|0.0001|cm2,sqcm,sq cm,square centimeter,square centimeters,square centimetre,square centimetres
dm²|Square Decimeters|0.01|dm2,sqdm
m²|Square Meters|1.0|m2,sqm,sq m,square meter,square meters,square metre,square metres
km²|Square Kilometers|1000000.0|km2,sqkm,sq km,square kilometer,square kilometers,square kilometre,square kilometres
in²|Square Inches|0.00064516|in2,sqin,sq in,square inch,square inches
ft²|Square Feet|0.09290304|ft2,sqft,sq ft,square foot,square feet
yd²|Square Yards|0.83612736|yd2,sqyd,sq yd,square yard,square yards
mi²|Square Miles|2589988.110336|mi2,sqmi,sq mi,square mile,square miles
acre|Acres|4046.8564224|acre,acres
ha|Hectares|10000.0|ha,hectare,hectares
volume
mL|Milliliters|1e-06|ml,milliliter,milliliters,millilitre,millilitres
µL|Microliters|1e-09|ul,µl,μl,microliter,microliters,microlitre,microlitres
cL|Centiliters|1e-05|cl,centiliter,centiliters,centilitre,centilitres
dL|Deciliters|0.0001|dl,deciliter,deciliters,decilitre,decilitres
L|Liters|0.001|l,liter,liters,litre,litres
kL|Kiloliters|1.0|kl,kiloliter,kiloliters,kilolitre,kilolitres
ML|Megaliters|1000.0|megaliter,megaliters,megalitre,megalitres
metric cup|Metric Cups|0.00025|metric cup,metric cups
bu|Bushels|0.03523907016688|bu,bushel,bushels
bbl|Barrels|0.158987294928|bbl,barrel,barrels
acre ft|Acre-Feet|1233.48183754752|acre foot,acre feet
cup|Cups|0.0002365882365|cup,cups
tbsp|Tablespoons|1.478676478125e-05|tbsp,tablespoon,tablespoons
tsp|Teaspoons|4.92892159375e-06|tsp,teaspoon,teaspoons
gal|Gallons|0.003785411784|gal,gallon,gallons
qt|Quarts|0.000946352946|qt,quart,quarts
pt|Pints|0.000473176473|pt,pint,pints
fl oz|Fluid Ounces|2.95735295625e-05|floz,fl oz
mm³|Cubic Millimeters|1e-09|mm3
cm³|Cubic Centimeters|1e-06|cm3,cc,cubic centimeter,cubic centimeters,cubic centimetre,cubic centimetres
dm³|Cubic Decimeters|0.001|dm3
m³|Cubic Meters|1.0|m3,cu m,cubic meter,cubic meters,cubic metre,cubic metres
in³|Cubic Inches|1.6387064e-05|in3,cu in,cubic inch,cubic inches
ft³|Cubic Feet|0.028316846592|ft3,cu ft,cubic foot,cubic feet
yd³|Cubic Yards|0.764554857984|yd3,cu yd,cubic yard,cubic yards
km³|Cubic Kilometers|1000000000.0|km3,cubic km,cubic kilometer,cubic kilometers,cubic kilometre,cubic kilometres
mi³|Cubic Miles|4168181825.440579584|mi3,cubic mi,cubic mile,cubic miles
gill|Gills|0.00011829411825|gill,gills
cord|Cords|3.624556363776|cord,cords
shot|Shots|4.436029434375e-05|shot,shots,jigger,jiggers
volumeFlow
L/s|Liters per Second|0.001|l/s,l/sec
L/min|Liters per Minute|1.6666666666666667e-05|l/min,lpm
L/h|Liters per Hour|2.7777777777777776e-07|l/h,l/hr,lph
m³/s|Cubic Meters per Second|1.0|m3/s,m3/sec
m³/h|Cubic Meters per Hour|0.0002777777777777778|m3/h,m3/hr
gal/min|Gallons per Minute|6.30901964e-05|gal/min,gpm
fuelEconomy
km/L|Kilometers per Liter|1000000.0|km/l
mpg|Miles per Gallon|425143.707430272|mpg
fuelConsumption
L/100km|Liters per 100 Kilometers|1e-08|l/100km
digitalStorage
bit|Bits|0.125|bit,bits
nibble|Nibbles|0.5|nibble,nibbles
B|Bytes|1.0|b,byte,bytes
kB|Kilobytes|1000.0|kb,kilobyte,kilobytes
MB|Megabytes|1000000.0|mb,megabyte,megabytes
GB|Gigabytes|1000000000.0|gb,gigabyte,gigabytes
TB|Terabytes|1000000000000.0|tb,terabyte,terabytes
PB|Petabytes|1000000000000000.0|pb,petabyte,petabytes
KiB|Kibibytes|1024.0|kib,kibibyte,kibibytes
MiB|Mebibytes|1048576.0|mib,mebibyte,mebibytes
GiB|Gibibytes|1073741824.0|gib,gibibyte,gibibytes
TiB|Tebibytes|1099511627776.0|tib,tebibyte,tebibytes
PiB|Pebibytes|1125899906842624.0|pib,pebibyte,pebibytes
EB|Exabytes|1e18|eb,exabyte,exabytes
EiB|Exbibytes|1152921504606846976.0|eib,exbibyte,exbibytes
ZB|Zettabytes|1e21|zb,zettabyte,zettabytes
YB|Yottabytes|1e24|yb,yottabyte,yottabytes
angle
rad|Radians|1.0|rad,radian,radians
deg|Degrees|0.017453292519943295|deg,degree,degrees,°
grad|Gradians|0.015707963267948967|grad,grads,gradian,gradians,gon
arcmin|Arcminutes|0.0002908882086657216|arcmin,arcminute,arcminutes
arcsec|Arcseconds|4.84813681109536e-06|arcsec,arcsecond,arcseconds
turn|Turns|6.283185307179586|turn,turns,rev,revolution,revolutions
speed
m/s|Meters per Second|1.0|mps,m/s,m/sec
km/h|Kilometers per Hour|0.2777777777777778|kmh,kph,km/h,km/hr,kmph
mph|Miles per Hour|0.44704|mph,mi/h,mi/hr
ft/s|Feet per Second|0.3048|fps,ft/s,ft/sec
kn|Knots|0.5144444444444445|kn,knot,knots
km/s|Kilometers per Second|1000.0|km/s,km/sec
mach|Mach|340.29|mach
in/s|Inches per Second|0.0254|ips,in/s
ft/min|Feet per Minute|0.00508|fpm,ft/min
pressure
Pa|Pascals|1.0|pa,pascal,pascals
hPa|Hectopascals|100.0|hpa
kPa|Kilopascals|1000.0|kpa
bar|Bar|100000.0|bar,bars
mbar|Millibar|100.0|mbar,millibar,millibars
psi|PSI|6894.757293168|psi
atm|Atmospheres|101325.0|atm,atmosphere,atmospheres
mmHg|Millimeters of Mercury|133.322387415|mmhg
Torr|Torr|133.32236842105263|torr
inHg|Inches of Mercury|3386.389|inhg
dataRate
bps|Bits per Second|0.125|bps
Kbps|Kilobits per Second|125.0|kbps,kbit/s,kb/s
Mbps|Megabits per Second|125000.0|mbps,mbit/s,mb/s
Gbps|Gigabits per Second|125000000.0|gbps,gbit/s,gb/s
Tbps|Terabits per Second|125000000000.0|tbps,tbit/s,tb/s
Bps|Bytes per Second|1.0|Bps
kBps|Kilobytes per Second|1000.0|kBps,KBps
MBps|Megabytes per Second|1000000.0|MBps
GBps|Gigabytes per Second|1000000000.0|GBps
TBps|Terabytes per Second|1000000000000.0|TBps
acceleration
m/s²|Meters per Second Squared|1.0|m/s2,mps2
ft/s²|Feet per Second Squared|0.3048|ft/s2,fps2
gee|Standard Gravity|9.80665|gee,gforce,g-force
force
N|Newtons|1.0|n,newton,newtons
dyn|Dynes|1e-05|dyn,dyne,dynes
kgf|Kilograms Force|9.80665|kgf,kp,kilogramforce
energy
J|Joules|1.0|j,joule,joules
kJ|Kilojoules|1000.0|kj,kilojoule,kilojoules
Wh|Watt Hours|3600.0|wh
mWh|Milliwatt Hours|3.6|mwh
kWh|Kilowatt Hours|3600000.0|kwh
MWh|Megawatt Hours|3600000000.0|MWh,megawatthour,megawatthours
GWh|Gigawatt Hours|3600000000000.0|GWh,gwh,gigawatthour,gigawatthours
TWh|Terawatt Hours|3600000000000000.0|TWh,twh,terawatthour,terawatthours
cal|Calories|4.184|cal,calorie,calories
kcal|Kilocalories|4184.0|kcal,kilocalorie,kilocalories
eV|Electronvolts|1.602176634e-19|ev,electronvolt,electronvolts
keV|Kiloelectronvolts|1.602176634e-16|kev
MeV|Megaelectronvolts|1.602176634e-13|mev
GeV|Gigaelectronvolts|1.602176634e-10|gev
erg|Ergs|1e-07|erg,ergs
thm|Therms|105480400.0|thm,therm,therms
ft·lbf|Foot-Pounds|1.3558179483314004|ftlb,ftlbf,foot pound,foot pounds
TNT|Tons of TNT|4184000000.0|tnt
power
W|Watts|1.0|w,watt,watts
mW|Milliwatts|0.001|mw,milliwatt,milliwatts
kW|Kilowatts|1000.0|kw,kilowatt,kilowatts
MW|Megawatts|1000000.0|MW,megawatt,megawatts
GW|Gigawatts|1000000000.0|GW,gigawatt,gigawatts
PS|Metric Horsepower|735.49875|PS,metric horsepower
BTU/h|BTU per Hour|0.29307107017222|btu/h,btu/hr,btuh
electricCurrent
A|Amperes|1.0|a,amp,amps,ampere,amperes
mA|Milliamperes|0.001|ma,milliamp,milliamps,milliampere,milliamperes
MA|Megaamperes|1000000.0|MA,megaamp,megaamps
µA|Microamperes|1e-06|ua,µa,μa,microamp,microamps
kA|Kiloamperes|1000.0|kA,kiloamp,kiloamps,kiloampere,kiloamperes
voltage
V|Volts|1.0|v,volt,volts
mV|Millivolts|0.001|mv,millivolt,millivolts
kV|Kilovolts|1000.0|kv,kilovolt,kilovolts
MV|Megavolts|1000000.0|MV,megavolt,megavolts
µV|Microvolts|1e-06|uv,µv,μv,microvolt,microvolts
resistance
Ω|Ohms|1.0|ω,ohm,ohms
mΩ|Milliohms|0.001|mω,milliohm,milliohms
kΩ|Kilohms|1000.0|kω,kohm,kohms,kilohm,kilohms,kiloohm,kiloohms
MΩ|Megohms|1000000.0|MΩ,megohm,megohms
µΩ|Microohms|1e-06|µω,μω,microohm,microohms
electricCharge
As|Coulombs|1.0|as,coulomb,coulombs
Ah|Ampere Hours|3600.0|ah,amphour,amphours
mAh|Milliampere Hours|3.6|mah,milliamphour,milliamphours
MAh|Megaampere Hours|3600000000.0|MAh
frequency
Hz|Hertz|1.0|hz,hertz
kHz|Kilohertz|1000.0|khz,kilohertz
MHz|Megahertz|1000000.0|mhz,megahertz
GHz|Gigahertz|1000000000.0|ghz,gigahertz
bpm|Beats per Minute|0.016666666666666666|bpm
volume
UK gal|UK Gallons|0.00454609|ukgal,ukgallon,ukgallons,imperial gallon,imperial gallons
UK qt|UK Quarts|0.0011365225|ukqt,ukquart,ukquarts,imperial quart,imperial quarts
UK pt|UK Pints|0.00056826125|ukpt,ukpint,ukpints,imperial pint,imperial pints
UK fl oz|UK Fluid Ounces|2.84130625e-05|ukfloz
UK tbsp|UK Tablespoons|1.7758164062499998e-05|uktbsp,imperial tablespoon,imperial tablespoons
UK tsp|UK Teaspoons|5.919388020833333e-06|uktsp,imperial teaspoon,imperial teaspoons
power
hp|Horsepower|745.6998715822702|hp,horsepower
energy
BTU|British Thermal Units|1055.05585262|btu
frequency
rpm|Revolutions per Minute|0.016666666666666666|rpm
rps|Revolutions per Second|1.0|rps,rev/s
rad/s|Radians per Second|0.15915494309189535|rad/s
force
lbf|Pounds Force|4.4482216152605|lbf,poundforce
pdl|Poundals|0.138254954376|pdl,poundal,poundals
pressure
ksi|KSI|6894757.293168|ksi
capacitance
F|Farads|1.0|farad,farads
mF|Millifarads|0.001|mF,millifarad,millifarads
µF|Microfarads|1e-06|uf,µf,μf,microfarad,microfarads
nF|Nanofarads|1e-09|nf,nanofarad,nanofarads
pF|Picofarads|1e-12|pf,picofarad,picofarads
inductance
H|Henries|1.0|henry,henries,henrys
mH|Millihenries|0.001|mH,millihenry,millihenries,millihenrys
µH|Microhenries|1e-06|uh,µh,μh,microhenry,microhenries,microhenrys
conductance
S|Siemens|1.0|siemens
mS|Millisiemens|0.001|millisiemens
µS|Microsiemens|1e-06|microsiemens
magneticFlux
Wb|Webers|1.0|wb,weber,webers
mWb|Milliwebers|0.001|mwb,milliweber,milliwebers
magneticFluxDensity
T|Teslas|1.0|tesla,teslas
mT|Milliteslas|0.001|mT,millitesla,milliteslas
µT|Microteslas|1e-06|µt,μt,microtesla,microteslas
G|Gauss|0.0001|gauss
torque
N·m|Newton Meters|1.0|Nm,newtonmeter,newtonmeters,newton meter,newton meters,newton metre,newton metres
lb·ft|Pound Feet|1.3558179483314004|lbft,lb ft,lbf ft,pound foot,pound feet
lb·in|Pound Inches|0.1129848290276167|lbin
oz·in|Ounce Inches|0.00706155176214271|ozin
substance
mol|Moles|1.0|mol,mole,moles
mmol|Millimoles|0.001|mmol,millimole,millimoles
µmol|Micromoles|1e-06|umol,µmol,μmol,micromole,micromoles
nmol|Nanomoles|1e-09|nmol,nanomole,nanomoles
"#;

pub(super) fn automatic(symbol: &str) -> Option<&'static str> {
    Some(match symbol {
        "mm" => "in",
        "cm" => "in",
        "m" => "ft",
        "km" => "mi",
        "dm" => "cm",
        "in" => "cm",
        "ft" => "m",
        "yd" => "m",
        "mi" => "km",
        "mg" => "g",
        "g" => "oz",
        "kg" => "lb",
        "oz" => "g",
        "lb" => "kg",
        "°C" => "f",
        "°F" => "c",
        "K" => "c",
        "ms" => "s",
        "s" => "ms",
        "min" => "s",
        "hr" => "min",
        "day" => "hr",
        "week" => "day",
        "mo" => "day",
        "yr" => "day",
        "workdays" => "hr",
        "mm²" => "in2",
        "cm²" => "in2",
        "m²" => "ft2",
        "km²" => "mi2",
        "in²" => "cm2",
        "ft²" => "m2",
        "yd²" => "m2",
        "mi²" => "km2",
        "acre" => "m2",
        "ha" => "acre",
        "dm²" => "cm2",
        "mL" => "floz",
        "L" => "gal",
        "cup" => "ml",
        "tbsp" => "ml",
        "tsp" => "ml",
        "gal" => "l",
        "qt" => "l",
        "pt" => "ml",
        "fl oz" => "ml",
        "cL" => "ml",
        "dL" => "ml",
        "mm³" => "ml",
        "cm³" => "ml",
        "dm³" => "l",
        "m³" => "l",
        "in³" => "ml",
        "ft³" => "l",
        "yd³" => "l",
        "L/s" => "l/min",
        "L/min" => "l/h",
        "L/h" => "l/min",
        "m³/s" => "l/s",
        "m³/h" => "l/min",
        "gal/min" => "l/min",
        "mpg" => "km/l",
        "km/L" => "mpg",
        "bit" => "b",
        "B" => "bit",
        "kB" => "kib",
        "MB" => "mib",
        "GB" => "gib",
        "TB" => "tib",
        "PB" => "tb",
        "KiB" => "kb",
        "MiB" => "mb",
        "GiB" => "gb",
        "TiB" => "tb",
        "deg" => "rad",
        "rad" => "deg",
        "grad" => "deg",
        "turn" => "deg",
        "arcmin" => "deg",
        "arcsec" => "deg",
        "km/h" => "mph",
        "mph" => "kmh",
        "m/s" => "kmh",
        "kn" => "kmh",
        "ft/s" => "mph",
        "bar" => "psi",
        "psi" => "bar",
        "atm" => "psi",
        "mbar" => "psi",
        "kPa" => "psi",
        "hPa" => "psi",
        "mmHg" => "psi",
        "Torr" => "psi",
        "Mbps" => "kbps",
        "Gbps" => "mbps",
        "Kbps" => "bps",
        "bps" => "kbps",
        "Tbps" => "gbps",
        "Bps" => "bps",
        "kBps" => "kbps",
        "MBps" => "mbps",
        "GBps" => "gbps",
        "TBps" => "tbps",
        "Wh" => "kwh",
        "mWh" => "wh",
        "kWh" => "wh",
        "MWh" => "kwh",
        "W" => "kw",
        "mW" => "w",
        "kW" => "w",
        "MW" => "kw",
        "A" => "ma",
        "mA" => "a",
        "µA" => "ma",
        "MA" => "a",
        "V" => "mv",
        "mV" => "v",
        "kV" => "v",
        "MV" => "kv",
        "Ω" => "kohm",
        "mΩ" => "ohm",
        "kΩ" => "ohm",
        "MΩ" => "kohm",
        "As" => "ah",
        "Ah" => "mah",
        "mAh" => "ah",
        "MAh" => "ah",
        "px" => "rem",
        "rem" => "px",
        "em" => "px",
        "ppi" => "px/cm",
        "px/cm" => "ppi",
        "px/mm" => "ppi",
        "px/m" => "ppi",
        _ => return None,
    })
}

pub(super) fn label(category: &str) -> &str {
    match category {
        "length" => "Length",
        "weight" => "Weight",
        "temperature" => "Temperature",
        "time" => "Time",
        "area" => "Area",
        "volume" => "Volume",
        "digitalStorage" => "Digital Storage",
        "angle" => "Angle",
        "speed" => "Speed",
        "pressure" => "Pressure",
        "dataRate" => "Data Transfer Rate",
        "acceleration" => "Acceleration",
        "force" => "Force",
        "energy" => "Energy",
        "power" => "Power",
        "frequency" => "Frequency",
        "electricCurrent" => "Electric Current",
        "voltage" => "Voltage",
        "resistance" => "Resistance",
        "electricCharge" => "Electric Charge",
        "volumeFlow" => "Volume Flow Rate",
        "capacitance" => "Capacitance",
        "inductance" => "Inductance",
        "conductance" => "Conductance",
        "magneticFlux" => "Magnetic Flux",
        "magneticFluxDensity" => "Magnetic Flux Density",
        "torque" => "Torque",
        "substance" => "Amount of Substance",
        "fuelEconomy" => "Fuel Economy",
        "fuelConsumption" => "Fuel Consumption",
        "compound" => "Compound Units",
        "pixels" => "Pixels",
        "pixelArea" => "Pixel Area",
        "pixelDensity" => "Pixel Density",
        "currency" => "Currency",
        _ => "Compound Units",
    }
}

fn dimensions(category: &str) -> Option<Dimension> {
    Some(Dimension(match category {
        "length" => [1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
        "weight" => [0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
        "time" => [0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0],
        "area" => [2.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
        "volume" => [3.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
        "digitalStorage" => [0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0],
        "speed" => [1.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 0.0],
        "pressure" => [-1.0, 1.0, -2.0, 0.0, 0.0, 0.0, 0.0, 0.0],
        "dataRate" => [0.0, 0.0, -1.0, 1.0, 0.0, 0.0, 0.0, 0.0],
        "acceleration" => [1.0, 0.0, -2.0, 0.0, 0.0, 0.0, 0.0, 0.0],
        "force" => [1.0, 1.0, -2.0, 0.0, 0.0, 0.0, 0.0, 0.0],
        "energy" => [2.0, 1.0, -2.0, 0.0, 0.0, 0.0, 0.0, 0.0],
        "power" => [2.0, 1.0, -3.0, 0.0, 0.0, 0.0, 0.0, 0.0],
        "frequency" => [0.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 0.0],
        "electricCurrent" => [0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0],
        "voltage" => [2.0, 1.0, -3.0, 0.0, -1.0, 0.0, 0.0, 0.0],
        "resistance" => [2.0, 1.0, -3.0, 0.0, -2.0, 0.0, 0.0, 0.0],
        "electricCharge" => [0.0, 0.0, 1.0, 0.0, 1.0, 0.0, 0.0, 0.0],
        "volumeFlow" => [3.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 0.0],
        "capacitance" => [-2.0, -1.0, 4.0, 0.0, 2.0, 0.0, 0.0, 0.0],
        "inductance" => [2.0, 1.0, -2.0, 0.0, -2.0, 0.0, 0.0, 0.0],
        "conductance" => [-2.0, -1.0, 3.0, 0.0, 2.0, 0.0, 0.0, 0.0],
        "magneticFlux" => [2.0, 1.0, -2.0, 0.0, -1.0, 0.0, 0.0, 0.0],
        "magneticFluxDensity" => [0.0, 1.0, -2.0, 0.0, -1.0, 0.0, 0.0, 0.0],
        "torque" => [2.0, 1.0, -2.0, 0.0, 0.0, 0.0, 0.0, 0.0],
        "substance" => [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0],
        "fuelEconomy" => [-2.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
        "fuelConsumption" => [2.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
        "pixels" => [0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0],
        "pixelArea" => [0.0, 0.0, 0.0, 0.0, 0.0, 2.0, 0.0, 0.0],
        "pixelDensity" => [-1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0],
        "currency" => [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0],
        _ => return None,
    }))
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Dimension([f64; 8]);

impl Dimension {
    pub(super) fn combined(self, rhs: Self, power: f64) -> Self {
        Self(std::array::from_fn(|i| self.0[i] + rhs.0[i] * power))
    }

    pub(super) fn raised(self, power: f64) -> Self {
        Self(self.0.map(|axis| axis * power))
    }

    pub(super) fn time(self) -> f64 {
        self.0[2]
    }

    pub(super) fn currency(self) -> f64 {
        self.0[6]
    }
}

#[derive(Clone, Debug)]
pub(super) struct Unit {
    pub(super) symbol: String,
    pub(super) name: String,
    pub(super) category: &'static str,
    pub(super) factor: f64,
    pub(super) offset: f64,
    pub(super) dimension: Option<Dimension>,
    pub(super) currency: Option<&'static str>,
}

impl Unit {
    fn new(symbol: &str, name: &str, category: &'static str, factor: f64, offset: f64) -> Self {
        Self {
            symbol: symbol.into(),
            name: name.into(),
            category,
            factor,
            offset,
            dimension: dimensions(category),
            currency: None,
        }
    }

    pub(super) fn money(code: &'static str, name: &'static str) -> Self {
        Self {
            currency: Some(code),
            ..Self::new(code, name, "currency", 1.0, 0.0)
        }
    }

    pub(super) fn compatible(&self, rhs: &Self) -> bool {
        self.category != "compound" && self.category == rhs.category
            || self.dimension.is_some() && self.dimension == rhs.dimension
    }

    pub(super) fn combine(&self, rhs: &Self, dividing: bool) -> Option<Self> {
        if self.currency.is_some() && rhs.currency.is_some() && self.currency != rhs.currency {
            return None;
        }
        let power = if dividing { -1.0 } else { 1.0 };
        let dimension = self.dimension?.combined(rhs.dimension?, power);
        let factor = self.factor * rhs.factor.powf(power);
        if dimension.currency().abs() > 1.0 || !factor.is_finite() || factor <= 0.0 {
            return None;
        }
        let right = if dividing && rhs.symbol.contains(['/', '·']) {
            format!("({})", rhs.symbol)
        } else {
            rhs.symbol.clone()
        };
        let symbol = format!("{}{}{right}", self.symbol, if dividing { "/" } else { "·" });
        Some(Self {
            dimension: Some(dimension),
            currency: (dimension.currency() != 0.0)
                .then(|| self.currency.or(rhs.currency))
                .flatten(),
            ..Self::new(&symbol, "Compound Units", "compound", factor, 0.0)
        })
    }

    pub(super) fn raised(&self, power: f64) -> Option<Self> {
        let dimension = self.dimension?.raised(power);
        let factor = self.factor.powf(power);
        let currency_power = dimension.currency();
        if currency_power.abs() > 1.0
            || currency_power.fract() != 0.0
            || !factor.is_finite()
            || factor <= 0.0
        {
            return None;
        }
        let base = if self.symbol.contains(['/', '·']) {
            format!("({})", self.symbol)
        } else {
            self.symbol.clone()
        };
        let suffix = match power {
            2.0 => "²".into(),
            3.0 => "³".into(),
            _ => format!("^{power}"),
        };
        Some(Self {
            dimension: Some(dimension),
            currency: (currency_power != 0.0).then_some(self.currency).flatten(),
            ..Self::new(
                &format!("{base}{suffix}"),
                "Compound Units",
                "compound",
                factor,
                0.0,
            )
        })
    }
}

static INDEX: LazyLock<HashMap<String, Unit>> = LazyLock::new(|| {
    let mut table = HashMap::with_capacity(1024);
    let mut category = "length";
    for line in RECORDS.lines().filter(|line| !line.is_empty()) {
        let record: Vec<_> = line.split('|').collect();
        match record.as_slice() {
            [next] => category = next,
            [symbol, name, factor, aliases, offset @ ..] => {
                let factor = factor.parse().expect("built-in unit has a numeric scale");
                let offset = offset.first().map_or(0.0, |offset| {
                    offset.parse().expect("built-in unit has a numeric offset")
                });
                let unit = Unit::new(symbol, name, category, factor, offset);
                for alias in aliases.split(',') {
                    table.insert(alias.to_owned(), unit.clone());
                }
            }
            _ => unreachable!("built-in unit has incomplete fields: {line}"),
        }
    }
    for (prefix, name, factor) in [
        ("p", "Pico", 1e-12),
        ("n", "Nano", 1e-9),
        ("µ", "Micro", 1e-6),
        ("m", "Milli", 1e-3),
        ("c", "Centi", 1e-2),
        ("d", "Deci", 1e-1),
        ("k", "Kilo", 1e3),
        ("M", "Mega", 1e6),
        ("G", "Giga", 1e9),
        ("T", "Tera", 1e12),
        ("P", "Peta", 1e15),
    ] {
        for key in ["m", "g", "s", "hz", "n", "j", "w", "pa"] {
            let Some(base) = table.get(key) else { continue };
            let symbol = format!("{prefix}{}", base.symbol);
            let name = format!("{name}{}", base.name.to_lowercase());
            let unit = Unit::new(&symbol, &name, base.category, base.factor * factor, 0.0);
            let mut aliases = vec![symbol, name.to_lowercase()];
            let noun = name.strip_suffix('s').unwrap_or(&name);
            aliases.push(noun.to_lowercase());
            if prefix == "µ" {
                aliases.extend([format!("u{}", base.symbol), format!("μ{}", base.symbol)]);
            }
            for alias in aliases {
                table.entry(alias).or_insert_with(|| unit.clone());
            }
        }
    }
    for (prefix, label, factor) in [
        ("", "", 1.0),
        ("k", "Kilo", 1e3),
        ("M", "Mega", 1e6),
        ("G", "Giga", 1e9),
        ("T", "Tera", 1e12),
        ("Ki", "Kibi", 1024.0),
        ("Mi", "Mebi", 1_048_576.0),
        ("Gi", "Gibi", 1_073_741_824.0),
        ("Ti", "Tebi", 1_099_511_627_776.0),
    ] {
        let bytes = format!("{prefix}B/s");
        let name = if label.is_empty() {
            "Bytes per Second".into()
        } else {
            format!("{label}bytes per Second")
        };
        table.insert(
            bytes.clone(),
            Unit::new(&bytes, &name, "dataRate", factor, 0.0),
        );
        if !prefix.is_empty() {
            let bits = format!("{prefix}bit");
            let rate = format!("{bits}/s");
            table.insert(
                bits.clone(),
                Unit::new(
                    &bits,
                    &format!("{label}bits"),
                    "digitalStorage",
                    factor / 8.0,
                    0.0,
                ),
            );
            table.insert(
                rate.clone(),
                Unit::new(
                    &rate,
                    &format!("{label}bits per Second"),
                    "dataRate",
                    factor / 8.0,
                    0.0,
                ),
            );
        }
    }
    table
});

pub(super) fn lookup(name: &str) -> Option<Unit> {
    INDEX
        .get(name)
        .or_else(|| INDEX.get(&name.to_lowercase()))
        .cloned()
}

pub(super) fn base(dimension: Dimension) -> Option<Unit> {
    [
        "m", "kg", "s", "m2", "m3", "b", "m/s", "pa", "bps", "m/s2", "n", "j", "w", "hz", "a", "v",
        "ohm", "as", "m3/s", "px", "px2", "ppi", "farad", "henry", "siemens", "wb", "tesla", "mol",
    ]
    .into_iter()
    .filter_map(lookup)
    .find(|unit| unit.dimension == Some(dimension))
}

pub(super) fn accrued(lhs: &Unit, rhs: &Unit) -> Option<Unit> {
    let (rate, time) = if lhs.category == "time" {
        (rhs, lhs)
    } else {
        (lhs, rhs)
    };
    if time.category != "time" {
        return None;
    }
    let symbol = rate.symbol.replace('²', "2").replace('³', "3");
    let numerator = match symbol.as_str() {
        "mph" => lookup("mi"),
        "kn" => lookup("nmi"),
        _ => symbol.split_once('/').and_then(|(name, _)| lookup(name)),
    };
    if let Some(unit) = numerator
        && unit.dimension == Some(rate.dimension?.combined(time.dimension?, 1.0))
    {
        return Some(unit);
    }
    if time.factor < 60.0 {
        return None;
    }
    match rate.category {
        "power" => lookup(if rate.factor >= 1000.0 { "kwh" } else { "wh" }),
        "electricCurrent" => lookup(if rate.factor <= 0.001 { "mah" } else { "ah" }),
        _ => None,
    }
}
