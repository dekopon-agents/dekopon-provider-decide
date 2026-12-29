@id("prompt-scout")
permit(principal in Dekopon::Group::"reviewers",
       action == Dekopon::Action::"agent.prompt",
       resource == Dekopon::Agent::"scout")
when { context.via == "gateway" };

@id("choose")
permit(principal in Dekopon::Group::"reviewers",
       action == Dekopon::Action::"decide.choose",
       resource == Dekopon::Provider::"decide")
when { context.via == "gateway" && context.agent == "scout" };

@id("choose-key")
permit(principal in Dekopon::Group::"reviewers",
       action == Dekopon::Action::"secret.use",
       resource == Dekopon::Secret::"drn:secret:example/decisions")
when { context.via == "gateway" && context.agent == "scout"
    && context.capability == "decide.choose" && context.sink == "httpBearer" };

@id("only-decisions")
forbid(principal, action, resource == Dekopon::Provider::"decide")
when { context has request }
unless { context.request.url.path == "/api/v1/decisions" };
