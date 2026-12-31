# Compatibility with older recordings and scripts

SC7Vitals 1.0.1 keeps the focus menu on Linux system monitoring. Choose **Auto focus** for [per-core load and cooling](USER_GUIDE.md#read-the-lower-right-pane).

The local source field and polling controls in 1.0.0 have been removed from Settings. You can still open older recordings. The command-line option `--source` remains for sampling and rendering in older scripts. The dashboard ignores saved sources and returns to Auto focus if the old focus was selected. Readings from this source are unsupported.

Older recordings can contain model or backend names. Review [recording privacy](USER_GUIDE.md#permissions-and-privacy) before sharing.
