# SC7Vitals security and privacy

Run under your normal Linux desktop account. The monitor and the per-user installer run with your normal permissions. System package installation uses the distribution’s usual authorization. The app reads operating-system counters and available driver interfaces. Stock COSMIC Files retains the permissions of your account. Opening or moving a document works like using a regular file manager.

The default workspace shares selections with the host. To prevent sharing at launch, use `SC7_VITALS_NO_CLIPBOARD=1`. Disabling sharing cannot retract data copied earlier. Drag and drop remains available. The nested compositor is intended for trusted local use.

Recordings and command-line output may reveal process IDs, names, timestamps and devices. Older recordings can also contain model and backend names. SC7Vitals ignores those fields during replay and omits them when you save a new copy. Screen masking via `--hide-pids` applies to the interface and rendered images. Redacted copies replace identifiers and use relative clocks, but numeric activity and capacities can still identify a machine or workload. Review data before sharing. Protect any redirected output and retain captures in trusted directories.

### Reporting a security issue

Use [GitHub private vulnerability reporting](https://github.com/SC7Labs/SC7Vitals/security/advisories/new) where available. If the form is unavailable, ask the maintainers for a private contact through the [issue tracker](https://github.com/SC7Labs/SC7Vitals/issues) without disclosing the problem. Send the affected version, platform, impact and a minimal example using synthetic data privately. Keep credentials, personal paths, real recordings and screenshots out of reports.
