@id("ask")
permit(principal == Dekopon::Principal::"pilot",
       action == Dekopon::Action::"decide.ask",
       resource == Dekopon::Provider::"decide")
when { context.via == "gateway" && context.agent == "scout" };

@id("ask-key")
permit(principal == Dekopon::Principal::"pilot",
       action == Dekopon::Action::"secret.use",
       resource == Dekopon::Secret::"drn:secret:example/decisions")
when { context.via == "gateway" && context.agent == "scout"
    && context.capability == "decide.ask" && context.sink == "httpBearer" };
