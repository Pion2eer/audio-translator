"""Writes core/catalog.json: languages, model files, sizes and checksums.

    python tools/gen_catalog.py <files.json> core/catalog.json

files.json: {file: {url,size,sha256,raw_size,raw_sha256}} for every model file (see hash_models.py).
"""
import json, sys

# code | english | russian | native | recognition file | code inside that file
L = """
en|English|Английский|English|en-ru-uk|en
ru|Russian|Русский|Русский|en-ru-uk|ru
uk|Ukrainian|Украинский|Українська|en-ru-uk|uk
es|Spanish|Испанский|Español|en-es-it-pt|es
it|Italian|Итальянский|Italiano|en-es-it-pt|it
pt|Portuguese|Португальский|Português|en-es-it-pt|pt
fr|French|Французский|Français|fr-de|fr
de|German|Немецкий|Deutsch|fr-de|de
zh|Chinese|Китайский|中文|zh|zh-Hans
yue|Cantonese|Кантонский|粵語|yue|yue
ja|Japanese|Японский|日本語|ja|ja
ko|Korean|Корейский|한국어|ko|ko
tr|Turkish|Турецкий|Türkçe|tr-az|tr
az|Azerbaijani|Азербайджанский|Azərbaycanca|tr-az|az
ar|Arabic|Арабский|العربية|ar|ar
fa|Persian|Персидский|فارسی|fa|fa
he|Hebrew|Иврит|עברית|he|he
hi|Hindi|Хинди|हिन्दी|hi-mr-ur|hi-Deva
mr|Marathi|Маратхи|मराठी|hi-mr-ur|mr-Deva
ur|Urdu|Урду|اردو|hi-mr-ur|ur
bn|Bengali|Бенгальский|বাংলা|bn|bn
gu|Gujarati|Гуджарати|ગુજરાતી|gu-bn-pa-si-or-as|gu
pa|Punjabi|Панджаби|ਪੰਜਾਬੀ|gu-bn-pa-si-or-as|pa
si|Sinhala|Сингальский|සිංහල|gu-bn-pa-si-or-as|si
or|Odia|Ория|ଓଡ଼ିଆ|gu-bn-pa-si-or-as|or
as|Assamese|Ассамский|অসমীয়া|gu-bn-pa-si-or-as|as
ta|Tamil|Тамильский|தமிழ்|ta-te-kn-ml|ta
te|Telugu|Телугу|తెలుగు|ta-te-kn-ml|te
kn|Kannada|Каннада|ಕನ್ನಡ|ta-te-kn-ml|kn
ml|Malayalam|Малаялам|മലയാളം|ta-te-kn-ml|ml
pl|Polish|Польский|Polski|pl-cs-sk|pl
cs|Czech|Чешский|Čeština|pl-cs-sk|cs
sk|Slovak|Словацкий|Slovenčina|pl-cs-sk|sk
bg|Bulgarian|Болгарский|Български|bg-sr-hr-bs-sl-mk|bg
sr|Serbian|Сербский|Српски|bg-sr-hr-bs-sl-mk|sr
hr|Croatian|Хорватский|Hrvatski|bg-sr-hr-bs-sl-mk|hr
bs|Bosnian|Боснийский|Bosanski|bg-sr-hr-bs-sl-mk|bs
sl|Slovenian|Словенский|Slovenščina|bg-sr-hr-bs-sl-mk|sl
mk|Macedonian|Македонский|Македонски|bg-sr-hr-bs-sl-mk|mk
be|Belarusian|Белорусский|Беларуская|be|be
nl|Dutch|Нидерландский|Nederlands|nl-sv-no-da-is-af|nl
sv|Swedish|Шведский|Svenska|nl-sv-no-da-is-af|sv
no|Norwegian|Норвежский|Norsk|nl-sv-no-da-is-af|no-Bokmål
da|Danish|Датский|Dansk|nl-sv-no-da-is-af|da
is|Icelandic|Исландский|Íslenska|nl-sv-no-da-is-af|is
af|Afrikaans|Африкаанс|Afrikaans|nl-sv-no-da-is-af|af
hu|Hungarian|Венгерский|Magyar|hu-fi-et|hu
fi|Finnish|Финский|Suomi|hu-fi-et|fi
et|Estonian|Эстонский|Eesti|hu-fi-et|et
lt|Lithuanian|Литовский|Lietuvių|lt-lv|lt
lv|Latvian|Латышский|Latviešu|lt-lv|lv
ro|Romanian|Румынский|Română|ro-sq|ro
sq|Albanian|Албанский|Shqip|ro-sq|sq
el|Greek|Греческий|Ελληνικά|el|el
ka|Georgian|Грузинский|ქართული|ka-hy|ka
hy|Armenian|Армянский|Հայերեն|ka-hy|hy
kk|Kazakh|Казахский|Қазақша|kk-ky|kk
ky|Kyrgyz|Киргизский|Кыргызча|kk-ky|ky
uz|Uzbek|Узбекский|Oʻzbekcha|uz|uz-Latn
tg|Tajik|Таджикский|Тоҷикӣ|tg|tg
tk|Turkmen|Туркменский|Türkmençe|tk|tk
tt|Tatar|Татарский|Татарча|tt-ba|tt
ba|Bashkir|Башкирский|Башҡортса|tt-ba|ba
mn|Mongolian|Монгольский|Монгол|mn|mn
ku|Kurdish|Курдский|Kurdî|ku|ku-Kurmanji
vi|Vietnamese|Вьетнамский|Tiếng Việt|vi|vi
id|Indonesian|Индонезийский|Bahasa Indonesia|id-ms|id
ms|Malay|Малайский|Bahasa Melayu|id-ms|ms
th|Thai|Тайский|ไทย|th-lo|th
lo|Lao|Лаосский|ລາວ|th-lo|lo
km|Khmer|Кхмерский|ខ្មែរ|en-km|km
my|Burmese|Бирманский|မြန်မာ|my|my
am|Amharic|Амхарский|አማርኛ|am|am
ca|Catalan|Каталанский|Català||
gl|Galician|Галисийский|Galego||
mt|Maltese|Мальтийский|Malti||
cy|Welsh|Валлийский|Cymraeg||
ne|Nepali|Непальский|नेपाली||
ps|Pashto|Пушту|پښتو||
so|Somali|Сомалийский|Soomaali||
tl|Filipino|Филиппинский|Filipino||
jv|Javanese|Яванский|Basa Jawa||
""".strip().splitlines()
# written variants offered as translation targets: code | base | english | russian | native
V = """
en-GB|en|English (UK)|Английский (Великобритания)|English (UK)
pt-PT|pt|Portuguese (Portugal)|Португальский (Португалия)|Português (Portugal)
zh-Hant|zh|Chinese (Traditional)|Китайский (традиционный)|繁體中文
sr-Latn|sr|Serbian (Latin)|Сербский (латиница)|Srpski
uz-Cyrl|uz|Uzbek (Cyrillic)|Узбекский (кириллица)|Ўзбекча
""".strip().splitlines()

files = json.load(open(sys.argv[1]))
langs = []
for l in L:
    code, en, ru, native, asr, asr_code = l.split("|")
    if asr: assert asr + ".tzf" in files, asr
    for s in ("", "_in", "_out"): assert f"{code}{s}.ttpack" in files, code
    langs.append(dict(code=code, base=code, en=en, ru=ru, native=native, asr=asr + ".tzf" if asr else None, asr_code=asr_code or None))
for l in V:
    code, base, en, ru, native = l.split("|")
    langs.append(dict(code=code, base=base, en=en, ru=ru, native=native, asr=None, asr_code=None))
packs = {f.split(".")[0] for f in files if f.endswith("_in.ttpack")}
missing = packs - {l["code"] + "_in" for l in langs}
assert not missing, missing
with open(sys.argv[2], "w", encoding="utf-8", newline="\n") as f:
    json.dump(dict(version=1, languages=langs, files=files), f, ensure_ascii=False, indent=0)
print(len(langs), "languages,", sum(1 for l in langs if l["asr"]), "with recognition")
