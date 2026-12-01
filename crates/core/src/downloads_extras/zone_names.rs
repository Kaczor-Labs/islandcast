// Ported from Tinycast, Tinycast/Features/Calculator/Model/CalcTimeZone.swift
// and CountryZoneData.generated.swift, commit ea30b309809b1337a7716c4239a28a119d831fc5,
// AGPL-3.0-or-later.

pub(super) fn alias(name: &str) -> Option<&'static str> {
    Some(match name {
        "cote d'ivoire" | "cote d’ivoire" | "ivory coast" => "Africa/Abidjan",
        "ghana" => "Africa/Accra",
        "ethiopia" => "Africa/Addis_Ababa",
        "algeria" => "Africa/Algiers",
        "eritrea" => "Africa/Asmara",
        "mali" => "Africa/Bamako",
        "central african republic" => "Africa/Bangui",
        "gambia" => "Africa/Banjul",
        "guinea-bissau" => "Africa/Bissau",
        "malawi" => "Africa/Blantyre",
        "congo (republic)" | "congo - brazzaville" => "Africa/Brazzaville",
        "burundi" => "Africa/Bujumbura",
        "alexandria" | "cai" | "egypt" | "giza" => "Africa/Cairo",
        "cmn" | "fes" | "marrakech" | "morocco" | "rabat" | "tangier" => "Africa/Casablanca",
        "guinea" => "Africa/Conakry",
        "senegal" => "Africa/Dakar",
        "tanzania" => "Africa/Dar_es_Salaam",
        "djibouti" => "Africa/Djibouti",
        "cameroon" => "Africa/Douala",
        "western sahara" => "Africa/El_Aaiun",
        "sierra leone" => "Africa/Freetown",
        "botswana" => "Africa/Gaborone",
        "zimbabwe" => "Africa/Harare",
        "cpt" | "durban" | "jnb" | "pretoria" | "south africa" | "soweto" => "Africa/Johannesburg",
        "south sudan" => "Africa/Juba",
        "uganda" => "Africa/Kampala",
        "sudan" => "Africa/Khartoum",
        "rwanda" => "Africa/Kigali",
        "congo (drc)" | "congo - kinshasa" => "Africa/Kinshasa",
        "abuja" | "ibadan" | "kano" | "los" | "nigeria" => "Africa/Lagos",
        "gabon" => "Africa/Libreville",
        "togo" => "Africa/Lome",
        "angola" => "Africa/Luanda",
        "zambia" => "Africa/Lusaka",
        "equatorial guinea" => "Africa/Malabo",
        "mozambique" => "Africa/Maputo",
        "lesotho" => "Africa/Maseru",
        "eswatini" | "swaziland" => "Africa/Mbabane",
        "somalia" => "Africa/Mogadishu",
        "liberia" => "Africa/Monrovia",
        "kenya" | "mombasa" | "nbo" => "Africa/Nairobi",
        "chad" => "Africa/Ndjamena",
        "niger" => "Africa/Niamey",
        "mauritania" => "Africa/Nouakchott",
        "burkina faso" => "Africa/Ouagadougou",
        "benin" => "Africa/Porto-Novo",
        "sao tome & principe" | "sao tome and principe" => "Africa/Sao_Tome",
        "libya" => "Africa/Tripoli",
        "tunisia" => "Africa/Tunis",
        "namibia" => "Africa/Windhoek",
        "anguilla" => "America/Anguilla",
        "antigua & barbuda" | "antigua and barbuda" => "America/Antigua",
        "argentina" | "eze" | "mendoza" | "rosario" => "America/Argentina/Buenos_Aires",
        "aruba" => "America/Aruba",
        "paraguay" => "America/Asuncion",
        "barbados" => "America/Barbados",
        "belize" => "America/Belize",
        "bog" | "cali" | "cartagena" | "colombia" | "medellin" => "America/Bogota",
        "venezuela" => "America/Caracas",
        "french guiana" => "America/Cayenne",
        "cayman islands" => "America/Cayman",
        "austin" | "cdt" | "cst" | "ct" | "dallas" | "dfw" | "houston" | "iah" | "kansas city"
        | "memphis" | "milwaukee" | "minneapolis" | "new orleans" | "oklahoma city" | "ord"
        | "san antonio" | "st louis" => "America/Chicago",
        "costa rica" => "America/Costa_Rica",
        "curacao" => "America/Curacao",
        "albuquerque" | "boise" | "den" | "mdt" | "mst" | "mt" | "salt lake city" => {
            "America/Denver"
        }
        "dominica" => "America/Dominica",
        "calgary" => "America/Edmonton",
        "el salvador" => "America/El_Salvador",
        "turks & caicos islands" | "turks and caicos islands" => "America/Grand_Turk",
        "grenada" => "America/Grenada",
        "guadeloupe" => "America/Guadeloupe",
        "guatemala" => "America/Guatemala",
        "ecuador" | "quito" => "America/Guayaquil",
        "guyana" => "America/Guyana",
        "cuba" => "America/Havana",
        "jamaica" => "America/Jamaica",
        "caribbean netherlands" => "America/Kralendijk",
        "bolivia" => "America/La_Paz",
        "arequipa" | "lim" | "peru" => "America/Lima",
        "fresno" | "la" | "las vegas" | "lax" | "oakland" | "pdt" | "portland" | "pst" | "pt"
        | "sacramento" | "san diego" | "san francisco" | "san jose" | "sea" | "seattle" | "sf"
        | "sfo" | "silicon valley" => "America/Los_Angeles",
        "sint maarten" => "America/Lower_Princes",
        "nicaragua" => "America/Managua",
        "st. martin" => "America/Marigot",
        "martinique" => "America/Martinique",
        "cdmx" | "guadalajara" | "mex" | "mexico" | "mexico city" | "puebla" => {
            "America/Mexico_City"
        }
        "st. pierre & miquelon" | "st. pierre and miquelon" => "America/Miquelon",
        "uruguay" => "America/Montevideo",
        "montserrat" => "America/Montserrat",
        "bahamas" => "America/Nassau",
        "atl" | "atlanta" | "baltimore" | "bos" | "boston" | "charlotte" | "cincinnati"
        | "cleveland" | "columbus" | "dc" | "edt" | "est" | "et" | "ewr" | "iad"
        | "indianapolis" | "jfk" | "louisville" | "mia" | "miami" | "nashville"
        | "new york city" | "nyc" | "orlando" | "philadelphia" | "pittsburgh" | "raleigh"
        | "tampa" | "united states" | "us" | "usa" | "washington" => "America/New_York",
        "greenland" => "America/Nuuk",
        "panama" => "America/Panama",
        "suriname" => "America/Paramaribo",
        "phx" => "America/Phoenix",
        "haiti" => "America/Port-au-Prince",
        "trinidad & tobago" | "trinidad and tobago" => "America/Port_of_Spain",
        "puerto rico" => "America/Puerto_Rico",
        "chile" | "scl" | "valparaiso" => "America/Santiago",
        "dominican republic" => "America/Santo_Domingo",
        "belo horizonte" | "brasilia" | "brazil" | "curitiba" | "gru" | "porto alegre"
        | "recife" | "rio" | "rio de janeiro" | "salvador" => "America/Sao_Paulo",
        "st. barthelemy" => "America/St_Barthelemy",
        "st. kitts & nevis" | "st. kitts and nevis" => "America/St_Kitts",
        "st. lucia" => "America/St_Lucia",
        "u.s. virgin islands" => "America/St_Thomas",
        "st. vincent & grenadines" | "st. vincent and grenadines" => "America/St_Vincent",
        "honduras" => "America/Tegucigalpa",
        "canada" | "montreal" | "ottawa" | "quebec" | "yul" | "yyz" => "America/Toronto",
        "british virgin islands" => "America/Tortola",
        "victoria" | "yvr" => "America/Vancouver",
        "svalbard & jan mayen" | "svalbard and jan mayen" => "Arctic/Longyearbyen",
        "yemen" => "Asia/Aden",
        "kazakhstan" => "Asia/Almaty",
        "jordan" => "Asia/Amman",
        "turkmenistan" => "Asia/Ashgabat",
        "iraq" => "Asia/Baghdad",
        "bahrain" | "manama" => "Asia/Bahrain",
        "azerbaijan" => "Asia/Baku",
        "bkk" | "chiang mai" | "phuket" | "thailand" => "Asia/Bangkok",
        "lebanon" => "Asia/Beirut",
        "kyrgyzstan" => "Asia/Bishkek",
        "brunei" => "Asia/Brunei",
        "sri lanka" => "Asia/Colombo",
        "syria" => "Asia/Damascus",
        "bangladesh" | "chattogram" | "chittagong" => "Asia/Dhaka",
        "east timor" | "timor-leste" => "Asia/Dili",
        "auh" | "dxb" | "sharjah" | "uae" | "united arab emirates" => "Asia/Dubai",
        "tajikistan" => "Asia/Dushanbe",
        "palestine" | "palestinian territories" => "Asia/Gaza",
        "da nang" | "haiphong" | "hanoi" | "hcmc" | "hue" | "saigon" | "vietnam" => {
            "Asia/Ho_Chi_Minh"
        }
        "hkg" | "hong kong" | "hong kong sar china" => "Asia/Hong_Kong",
        "bali" | "bandung" | "cgk" | "denpasar" | "indonesia" | "medan" | "surabaya" => {
            "Asia/Jakarta"
        }
        "haifa" | "israel" => "Asia/Jerusalem",
        "afghanistan" => "Asia/Kabul",
        "faisalabad" | "islamabad" | "lahore" | "multan" | "pakistan" | "peshawar"
        | "rawalpindi" => "Asia/Karachi",
        "nepal" => "Asia/Kathmandu",
        "agra" | "ahmedabad" | "allahabad" | "amritsar" | "aurangabad" | "bangalore"
        | "bengaluru" | "bhopal" | "bhubaneswar" | "blr" | "bom" | "chandigarh" | "chennai"
        | "cochin" | "coimbatore" | "cuttack" | "dehradun" | "del" | "delhi" | "dhanbad"
        | "faridabad" | "ghaziabad" | "goa" | "gurgaon" | "gurugram" | "guwahati" | "gwalior"
        | "howrah" | "hyderabad" | "india" | "indore" | "ist" | "jabalpur" | "jaipur"
        | "jamshedpur" | "jodhpur" | "kanpur" | "kochi" | "kolkata" | "kota" | "lucknow"
        | "ludhiana" | "madurai" | "meerut" | "mumbai" | "mysore" | "mysuru" | "nagpur"
        | "nashik" | "navi mumbai" | "new delhi" | "noida" | "panaji" | "patna" | "pondicherry"
        | "prayagraj" | "puducherry" | "pune" | "raipur" | "rajkot" | "ranchi" | "shimla"
        | "siliguri" | "srinagar" | "surat" | "thane" | "thiruvananthapuram" | "tirupati"
        | "trivandrum" | "udaipur" | "vadodara" | "varanasi" | "vijayawada" | "visakhapatnam"
        | "vizag" => "Asia/Kolkata",
        "johor bahru" | "kul" | "malaysia" | "penang" => "Asia/Kuala_Lumpur",
        "kuwait" | "kuwait city" => "Asia/Kuwait",
        "macao" | "macao sar china" => "Asia/Macau",
        "cebu" | "davao" | "mnl" | "philippines" => "Asia/Manila",
        "oman" => "Asia/Muscat",
        "cyprus" => "Asia/Nicosia",
        "cambodia" => "Asia/Phnom_Penh",
        "north korea" => "Asia/Pyongyang",
        "doh" | "doha" | "qatar" => "Asia/Qatar",
        "dammam" | "jeddah" | "mecca" | "medina" | "saudi arabia" => "Asia/Riyadh",
        "busan" | "daegu" | "icn" | "incheon" | "kst" | "south korea" => "Asia/Seoul",
        "beijing" | "chengdu" | "china" | "guangzhou" | "hangzhou" | "kunming" | "nanjing"
        | "pek" | "pvg" | "qingdao" | "shenyang" | "shenzhen" | "suzhou" | "tianjin" | "wuhan"
        | "xiamen" | "xian" => "Asia/Shanghai",
        "sgp" | "sin" | "singapore" => "Asia/Singapore",
        "kaohsiung" | "taichung" | "taiwan" => "Asia/Taipei",
        "uzbekistan" => "Asia/Tashkent",
        "georgia" => "Asia/Tbilisi",
        "iran" => "Asia/Tehran",
        "tel aviv" | "tlv" => "Asia/Tel_Aviv",
        "bhutan" => "Asia/Thimphu",
        "fukuoka" | "hiroshima" | "hnd" | "japan" | "jst" | "kix" | "kobe" | "kyoto" | "nagoya"
        | "nara" | "nrt" | "okinawa" | "osaka" | "sapporo" | "sendai" | "yokohama" => "Asia/Tokyo",
        "mongolia" => "Asia/Ulaanbaatar",
        "laos" => "Asia/Vientiane",
        "myanmar" | "myanmar (burma)" => "Asia/Yangon",
        "armenia" => "Asia/Yerevan",
        "bermuda" => "Atlantic/Bermuda",
        "cabo verde" | "cape verde" => "Atlantic/Cape_Verde",
        "faroe islands" => "Atlantic/Faroe",
        "iceland" => "Atlantic/Reykjavik",
        "south georgia & south sandwich islands" | "south georgia and south sandwich islands" => {
            "Atlantic/South_Georgia"
        }
        "st. helena" => "Atlantic/St_Helena",
        "falkland islands" | "falkland islands (islas malvinas)" => "Atlantic/Stanley",
        "bne" | "brisbane" | "gold coast" => "Australia/Brisbane",
        "mel" | "melbourne" => "Australia/Melbourne",
        "per" | "perth" => "Australia/Perth",
        "aedt" | "aest" | "australia" | "canberra" | "newcastle" | "syd" => "Australia/Sydney",
        "ams" | "den haag" | "eindhoven" | "netherlands" | "rotterdam" | "the hague"
        | "utrecht" => "Europe/Amsterdam",
        "andorra" => "Europe/Andorra",
        "ath" | "greece" | "thessaloniki" => "Europe/Athens",
        "serbia" => "Europe/Belgrade",
        "augsburg" | "ber" | "bonn" | "bremen" | "cologne" | "dortmund" | "dresden"
        | "dusseldorf" | "essen" | "fra" | "frankfurt" | "freiburg" | "germany" | "hamburg"
        | "hannover" | "hanover" | "karlsruhe" | "kiel" | "koln" | "leipzig" | "mannheim"
        | "muc" | "munchen" | "munich" | "munster" | "nuremberg" | "nurnberg" | "stuttgart"
        | "txl" => "Europe/Berlin",
        "slovakia" => "Europe/Bratislava",
        "antwerp" | "belgium" | "bru" | "bruges" | "ghent" => "Europe/Brussels",
        "romania" => "Europe/Bucharest",
        "bud" | "hungary" => "Europe/Budapest",
        "moldova" => "Europe/Chisinau",
        "aarhus" | "cph" | "denmark" | "odense" => "Europe/Copenhagen",
        "cork" | "dub" | "galway" | "ireland" => "Europe/Dublin",
        "gibraltar" => "Europe/Gibraltar",
        "guernsey" => "Europe/Guernsey",
        "finland" | "hel" | "tampere" | "turku" => "Europe/Helsinki",
        "isle of man" => "Europe/Isle_of_Man",
        "ankara" | "izmir" | "turkey" | "turkiye" => "Europe/Istanbul",
        "jersey" => "Europe/Jersey",
        "kyiv" | "lviv" | "odesa" | "ukraine" => "Europe/Kyiv",
        "lis" | "porto" | "portugal" => "Europe/Lisbon",
        "slovenia" => "Europe/Ljubljana",
        "belfast" | "birmingham" | "bristol" | "bst" | "cambridge" | "cardiff" | "edinburgh"
        | "glasgow" | "ldn" | "leeds" | "lgw" | "lhr" | "liverpool" | "manchester" | "oxford"
        | "uk" | "united kingdom" => "Europe/London",
        "luxembourg" => "Europe/Luxembourg",
        "barcelona" | "bcn" | "bilbao" | "malaga" | "seville" | "spain" | "valencia"
        | "zaragoza" => "Europe/Madrid",
        "malta" | "valletta" => "Europe/Malta",
        "aland islands" => "Europe/Mariehamn",
        "belarus" => "Europe/Minsk",
        "monaco" => "Europe/Monaco",
        "led" | "russia" | "st petersburg" | "svo" => "Europe/Moscow",
        "bergen" | "norway" | "osl" | "trondheim" => "Europe/Oslo",
        "bordeaux" | "cdg" | "cest" | "cet" | "france" | "lille" | "lyon" | "marseille"
        | "nantes" | "nice" | "ory" | "strasbourg" | "toulouse" => "Europe/Paris",
        "montenegro" => "Europe/Podgorica",
        "brno" | "czech republic" | "czechia" | "ostrava" | "prg" => "Europe/Prague",
        "latvia" => "Europe/Riga",
        "bologna" | "fco" | "florence" | "genoa" | "italy" | "milan" | "mxp" | "naples"
        | "palermo" | "turin" | "venice" | "verona" => "Europe/Rome",
        "san marino" => "Europe/San_Marino",
        "bosnia" | "bosnia & herzegovina" | "bosnia and herzegovina" => "Europe/Sarajevo",
        "north macedonia" => "Europe/Skopje",
        "bulgaria" => "Europe/Sofia",
        "arn" | "gothenburg" | "malmo" | "sweden" => "Europe/Stockholm",
        "estonia" => "Europe/Tallinn",
        "albania" => "Europe/Tirane",
        "liechtenstein" => "Europe/Vaduz",
        "vatican city" => "Europe/Vatican",
        "austria" | "bregenz" | "dornbirn" | "graz" | "innsbruck" | "klagenfurt" | "linz"
        | "salzburg" | "st polten" | "vie" | "villach" | "wels" | "wien" => "Europe/Vienna",
        "lithuania" => "Europe/Vilnius",
        "gdansk" | "krakow" | "lodz" | "poland" | "poznan" | "waw" | "wroclaw" => "Europe/Warsaw",
        "croatia" => "Europe/Zagreb",
        "basel" | "bern" | "geneva" | "gva" | "lausanne" | "lucerne" | "lugano" | "luzern"
        | "st gallen" | "switzerland" | "winterthur" | "zrh" => "Europe/Zurich",
        "gmt" => "GMT",
        "madagascar" => "Indian/Antananarivo",
        "british indian ocean territory" | "chagos archipelago" => "Indian/Chagos",
        "christmas island" => "Indian/Christmas",
        "cocos (keeling) islands" | "cocos islands" => "Indian/Cocos",
        "comoros" => "Indian/Comoro",
        "french southern territories" => "Indian/Kerguelen",
        "seychelles" => "Indian/Mahe",
        "maldives" => "Indian/Maldives",
        "mauritius" => "Indian/Mauritius",
        "mayotte" => "Indian/Mayotte",
        "reunion" => "Indian/Reunion",
        "samoa" => "Pacific/Apia",
        "akl" | "aotearoa new zealand" | "christchurch" | "new zealand" | "wellington" => {
            "Pacific/Auckland"
        }
        "vanuatu" => "Pacific/Efate",
        "tokelau" => "Pacific/Fakaofo",
        "fiji" => "Pacific/Fiji",
        "tuvalu" => "Pacific/Funafuti",
        "solomon islands" => "Pacific/Guadalcanal",
        "guam" => "Pacific/Guam",
        "marshall islands" => "Pacific/Majuro",
        "nauru" => "Pacific/Nauru",
        "niue" => "Pacific/Niue",
        "norfolk island" => "Pacific/Norfolk",
        "new caledonia" => "Pacific/Noumea",
        "american samoa" => "Pacific/Pago_Pago",
        "palau" => "Pacific/Palau",
        "pitcairn" | "pitcairn islands" => "Pacific/Pitcairn",
        "micronesia" => "Pacific/Pohnpei",
        "papua new guinea" => "Pacific/Port_Moresby",
        "cook islands" => "Pacific/Rarotonga",
        "northern mariana islands" => "Pacific/Saipan",
        "french polynesia" => "Pacific/Tahiti",
        "kiribati" => "Pacific/Tarawa",
        "tonga" => "Pacific/Tongatapu",
        "wallis & futuna" | "wallis and futuna" => "Pacific/Wallis",
        "utc" | "zulu" => "UTC",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::alias;

    #[test]
    fn country_zones_are_present_in_the_time_zone_database() {
        let ids = "Africa/Abidjan Africa/Accra Africa/Addis_Ababa Africa/Algiers Africa/Asmara Africa/Bamako Africa/Bangui Africa/Banjul Africa/Bissau Africa/Blantyre Africa/Brazzaville Africa/Bujumbura Africa/Cairo Africa/Casablanca Africa/Conakry Africa/Dakar Africa/Dar_es_Salaam Africa/Djibouti Africa/Douala Africa/El_Aaiun Africa/Freetown Africa/Gaborone Africa/Harare Africa/Johannesburg Africa/Juba Africa/Kampala Africa/Khartoum Africa/Kigali Africa/Kinshasa Africa/Lagos Africa/Libreville Africa/Lome Africa/Luanda Africa/Lusaka Africa/Malabo Africa/Maputo Africa/Maseru Africa/Mbabane Africa/Mogadishu Africa/Monrovia Africa/Nairobi Africa/Ndjamena Africa/Niamey Africa/Nouakchott Africa/Ouagadougou Africa/Porto-Novo Africa/Sao_Tome Africa/Tripoli Africa/Tunis Africa/Windhoek America/Anguilla America/Antigua America/Argentina/Buenos_Aires America/Aruba America/Asuncion America/Barbados America/Belize America/Bogota America/Caracas America/Cayenne America/Cayman America/Costa_Rica America/Curacao America/Dominica America/El_Salvador America/Grand_Turk America/Grenada America/Guadeloupe America/Guatemala America/Guayaquil America/Guyana America/Havana America/Jamaica America/Kralendijk America/La_Paz America/Lima America/Lower_Princes America/Managua America/Marigot America/Martinique America/Mexico_City America/Miquelon America/Montevideo America/Montserrat America/Nassau America/New_York America/Nuuk America/Panama America/Paramaribo America/Port-au-Prince America/Port_of_Spain America/Puerto_Rico America/Santiago America/Santo_Domingo America/Sao_Paulo America/St_Barthelemy America/St_Kitts America/St_Lucia America/St_Thomas America/St_Vincent America/Tegucigalpa America/Toronto America/Tortola Arctic/Longyearbyen Asia/Aden Asia/Almaty Asia/Amman Asia/Ashgabat Asia/Baghdad Asia/Bahrain Asia/Baku Asia/Bangkok Asia/Beirut Asia/Bishkek Asia/Brunei Asia/Colombo Asia/Damascus Asia/Dhaka Asia/Dili Asia/Dubai Asia/Dushanbe Asia/Gaza Asia/Ho_Chi_Minh Asia/Hong_Kong Asia/Jakarta Asia/Jerusalem Asia/Kabul Asia/Karachi Asia/Kathmandu Asia/Kolkata Asia/Kuala_Lumpur Asia/Kuwait Asia/Macau Asia/Manila Asia/Muscat Asia/Nicosia Asia/Phnom_Penh Asia/Pyongyang Asia/Qatar Asia/Riyadh Asia/Seoul Asia/Shanghai Asia/Singapore Asia/Taipei Asia/Tashkent Asia/Tbilisi Asia/Tehran Asia/Thimphu Asia/Tokyo Asia/Ulaanbaatar Asia/Vientiane Asia/Yangon Asia/Yerevan Atlantic/Bermuda Atlantic/Cape_Verde Atlantic/Faroe Atlantic/Reykjavik Atlantic/South_Georgia Atlantic/St_Helena Atlantic/Stanley Australia/Sydney Europe/Amsterdam Europe/Andorra Europe/Athens Europe/Belgrade Europe/Berlin Europe/Bratislava Europe/Brussels Europe/Bucharest Europe/Budapest Europe/Chisinau Europe/Copenhagen Europe/Dublin Europe/Gibraltar Europe/Guernsey Europe/Helsinki Europe/Isle_of_Man Europe/Istanbul Europe/Jersey Europe/Kyiv Europe/Lisbon Europe/Ljubljana Europe/London Europe/Luxembourg Europe/Madrid Europe/Malta Europe/Mariehamn Europe/Minsk Europe/Monaco Europe/Moscow Europe/Oslo Europe/Paris Europe/Podgorica Europe/Prague Europe/Riga Europe/Rome Europe/San_Marino Europe/Sarajevo Europe/Skopje Europe/Sofia Europe/Stockholm Europe/Tallinn Europe/Tirane Europe/Vaduz Europe/Vatican Europe/Vienna Europe/Vilnius Europe/Warsaw Europe/Zagreb Europe/Zurich Indian/Antananarivo Indian/Chagos Indian/Christmas Indian/Cocos Indian/Comoro Indian/Kerguelen Indian/Mahe Indian/Maldives Indian/Mauritius Indian/Mayotte Indian/Reunion Pacific/Apia Pacific/Auckland Pacific/Efate Pacific/Fakaofo Pacific/Fiji Pacific/Funafuti Pacific/Guadalcanal Pacific/Guam Pacific/Majuro Pacific/Nauru Pacific/Niue Pacific/Norfolk Pacific/Noumea Pacific/Pago_Pago Pacific/Palau Pacific/Pitcairn Pacific/Pohnpei Pacific/Port_Moresby Pacific/Rarotonga Pacific/Saipan Pacific/Tahiti Pacific/Tarawa Pacific/Tongatapu Pacific/Wallis";
        for id in ids.split_whitespace() {
            assert!(id.parse::<chrono_tz::Tz>().is_ok(), "{id}");
        }
        for country in [
            "canada",
            "australia",
            "united states",
            "united kingdom",
            "china",
        ] {
            assert!(alias(country).is_some(), "{country}");
        }
    }
}
