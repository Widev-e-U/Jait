## Design

Apply the record ID as the last SQL sort key before limiting candidates in each index. Keep relevance and recency ahead of the ID. Keep the existing merge order for equal ranks across the two sources and the existing owner and project predicates.
