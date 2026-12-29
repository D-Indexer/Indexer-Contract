# Cost estimation

`scripts/cost_model.py` simulates each user action and reports protocol, resource, and modeled
rent costs. `estimate_cost` returns `{protocolFee, resourceFee, rentFee, total, token}` so SDKs
can expose one consistent wallet estimate. Rent is derived from the transaction footprint and
the persistent/instance TTL constants; estimates should be refreshed immediately before signing.
