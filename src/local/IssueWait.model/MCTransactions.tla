--------------------------- MODULE MCTransactions ---------------------------
EXTENDS Transactions
S == INSTANCE TransactionsSpec
NoLateGrant == S!NoLateGrant
Snapshot == S!Snapshot
OriginalCause == S!OriginalCause
Priority == S!Priority
=============================================================================
