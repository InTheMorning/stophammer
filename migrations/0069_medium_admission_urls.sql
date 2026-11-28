-- ADR 0110 §3.4: Admission lists are local operator data.
CREATE TABLE IF NOT EXISTS medium_admission_urls (
    medium_group TEXT NOT NULL,
    url TEXT NOT NULL,
    PRIMARY KEY (medium_group, url)
) STRICT;
