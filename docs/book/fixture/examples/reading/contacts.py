def clip(line):
    return line[:72]


def _legacy_header(record):
    return "#" + read_name(record)


def read_name(record):
    value = record.get("name")
    if value is None:
        return ""
    return str(value).strip()


def read_email(record):
    value = record.get("email")
    if value is None:
        return ""
    return str(value).strip()


def read_phone(record):
    value = record.get("phone")
    if value is None:
        return ""
    return str(value).strip()


def read_street(record):
    value = record.get("street")
    if value is None:
        return ""
    return str(value).strip()


def read_city(record):
    value = record.get("city")
    if value is None:
        return ""
    return str(value).strip()


def read_region(record):
    value = record.get("region")
    if value is None:
        return ""
    return str(value).strip()


def read_postcode(record):
    value = record.get("postcode")
    if value is None:
        return ""
    return str(value).strip()


def read_country(record):
    value = record.get("country")
    if value is None:
        return ""
    return str(value).strip()


def read_company(record):
    value = record.get("company")
    if value is None:
        return ""
    return str(value).strip()


def read_title(record):
    value = record.get("title")
    if value is None:
        return ""
    return str(value).strip()


def read_notes(record):
    value = record.get("notes")
    if value is None:
        return ""
    return str(value).strip()


def read_status(record):
    value = record.get("status")
    if value is None:
        return ""
    return str(value).strip()


def read_owner(record):
    value = record.get("owner")
    if value is None:
        return ""
    return str(value).strip()


def read_source(record):
    value = record.get("source")
    if value is None:
        return ""
    return str(value).strip()


def read_created(record):
    value = record.get("created")
    if value is None:
        return ""
    return str(value).strip()


def read_updated(record):
    value = record.get("updated")
    if value is None:
        return ""
    return str(value).strip()


def read_currency(record):
    value = record.get("currency")
    if value is None:
        return ""
    return str(value).strip()


def read_language(record):
    value = record.get("language")
    if value is None:
        return ""
    return str(value).strip()


def read_timezone(record):
    value = record.get("timezone")
    if value is None:
        return ""
    return str(value).strip()


def read_segment(record):
    value = record.get("segment")
    if value is None:
        return ""
    return str(value).strip()


def read_score(record):
    value = record.get("score")
    if value is None:
        return ""
    return str(value).strip()


def read_rating(record):
    value = record.get("rating")
    if value is None:
        return ""
    return str(value).strip()


def read_tier(record):
    value = record.get("tier")
    if value is None:
        return ""
    return str(value).strip()


def read_channel(record):
    value = record.get("channel")
    if value is None:
        return ""
    return str(value).strip()


def read_referrer(record):
    value = record.get("referrer")
    if value is None:
        return ""
    return str(value).strip()


def read_campaign(record):
    value = record.get("campaign")
    if value is None:
        return ""
    return str(value).strip()


def read_website(record):
    value = record.get("website")
    if value is None:
        return ""
    return str(value).strip()


def read_industry(record):
    value = record.get("industry")
    if value is None:
        return ""
    return str(value).strip()


def read_revenue(record):
    value = record.get("revenue")
    if value is None:
        return ""
    return str(value).strip()


def read_employees(record):
    value = record.get("employees")
    if value is None:
        return ""
    return str(value).strip()


def read_birthday(record):
    value = record.get("birthday")
    if value is None:
        return ""
    return str(value).strip()


def read_gender(record):
    value = record.get("gender")
    if value is None:
        return ""
    return str(value).strip()


def read_salutation(record):
    value = record.get("salutation")
    if value is None:
        return ""
    return str(value).strip()


def read_suffix(record):
    value = record.get("suffix")
    if value is None:
        return ""
    return str(value).strip()


def read_nickname(record):
    value = record.get("nickname")
    if value is None:
        return ""
    return str(value).strip()


def read_pronouns(record):
    value = record.get("pronouns")
    if value is None:
        return ""
    return str(value).strip()


def read_manager(record):
    value = record.get("manager")
    if value is None:
        return ""
    return str(value).strip()


def read_department(record):
    value = record.get("department")
    if value is None:
        return ""
    return str(value).strip()


def read_office(record):
    value = record.get("office")
    if value is None:
        return ""
    return str(value).strip()


def read_extension(record):
    value = record.get("extension")
    if value is None:
        return ""
    return str(value).strip()


def read_mobile(record):
    value = record.get("mobile")
    if value is None:
        return ""
    return str(value).strip()


def read_fax(record):
    value = record.get("fax")
    if value is None:
        return ""
    return str(value).strip()


def read_twitter(record):
    value = record.get("twitter")
    if value is None:
        return ""
    return str(value).strip()


def read_linkedin(record):
    value = record.get("linkedin")
    if value is None:
        return ""
    return str(value).strip()


def render(record):
    lines = [read_name(record), read_email(record)]
    return "\n".join(clip(line) for line in lines)

