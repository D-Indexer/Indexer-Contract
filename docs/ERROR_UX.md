# Error UX guide

`errors.json` is the canonical machine-readable error catalog. Error doc comments may add
`Action: ...` and `Retryable: ...` tags; the generator carries those fields through unchanged.

| Error family | Recommended UI |
| --- | --- |
| Expired or too early | Explain the ledger/time condition and offer retry/countdown. |
| Authorization and blocked address | Show the required account or contact administrator. |
| Invalid input | Highlight the field and display the user message before retrying. |
| Temporary resource failure | Disable duplicate submission and retry with backoff. |

Clients should prefer `action` when present and treat `retryable` as guidance, not permission to
retry blindly. Unknown fields must be ignored for forward compatibility.
