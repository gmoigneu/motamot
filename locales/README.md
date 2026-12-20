# Interface translations

`en.json` and `fr.json` contain the interface catalog. Keys are the English source strings; keep the same keys in both files and preserve any `{placeholder}` names in each translation. The files are embedded in the app at build time, so rebuild after editing them. Missing entries fall back to the English source text.

The selected interface language is independent of the recording language. Transcribed speech and generated summaries are not translated by the interface setting.
