## Design

Treat the gateway field as nullable. Add a gateway node and its connections when gateway metadata is present. Keep devices, mesh nodes, hosts, and resources available in either case. Omit links whose target is absent from the graph.
