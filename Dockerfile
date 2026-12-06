# The image of the application: the ASP.NET Core runtime, the client tools of PostgreSQL that
# the application backs the database up with, and the published application. Nothing is built
# here. The application is published first, into the folder `publish` at the root, on any
# machine, and the image takes it from there:
#
#   dotnet publish src/Ecnanib/Ecnanib.csproj --configuration Release --output publish
#   docker build -t ecnanib .
#
# The image carries the tracked appsettings.json, with its values for development on one
# machine and the master key that is in source control. A deployment gives its own values: its
# own file over /app/appsettings.json, which is the only way to take the tracked master key
# out, and variables such as ConnectionStrings__EcnanibDbContext. See docs/configuration.md.
FROM mcr.microsoft.com/dotnet/aspnet:10.0-noble

# pg_dump and pg_restore, of the version of the server or later: the server is PostgreSQL 18,
# and the distribution has an earlier one, so they come from the repository of PostgreSQL. The
# tracked configuration file names them without a path. See "The tools" in docs/backups.md.
# The key of the repository goes into a folder that is there already, and apt, which does not
# read it as root, is let read it.
ADD https://www.postgresql.org/media/keys/ACCC4CF8.asc /etc/apt/keyrings/apt.postgresql.org.asc
RUN . /etc/os-release \
    && chmod 644 /etc/apt/keyrings/apt.postgresql.org.asc \
    && echo "deb [signed-by=/etc/apt/keyrings/apt.postgresql.org.asc] https://apt.postgresql.org/pub/repos/apt $VERSION_CODENAME-pgdg main" > /etc/apt/sources.list.d/pgdg.list \
    && apt-get update \
    && apt-get install --yes --no-install-recommends postgresql-client-18 \
    && rm -rf /var/lib/apt/lists/*
ENV PATH=/usr/lib/postgresql/18/bin:$PATH

# The content root, which the paths of the configuration file start from.
WORKDIR /app
COPY publish/ ./

# The two folders that the application writes to, for its account alone: the log files, and the
# backups, which hold everything that the database holds. Both are lost with the container
# unless a deployment mounts a volume over them. See docs/logging.md and docs/backups.md.
RUN install --directory --owner="$APP_UID" --mode=0700 logs backups

# The account that the runtime image has for an application, which is not root.
USER $APP_UID

# Plain HTTP, which the runtime image listens with on this port. The application serves no
# request over plain HTTP: a proxy in front of it terminates TLS, and the deployment sets
# ASPNETCORE_FORWARDEDHEADERS_ENABLED=true. See "Behind a proxy that terminates TLS" in
# docs/security.md.
EXPOSE 8080

# Started with the runtime of the image, and not with the executable that a publish makes for
# the machine it ran on, which may be another kind of machine than this one.
#
# The application takes up to Application:ShutdownSeconds to stop in, 120 in the tracked file,
# and Docker kills a container after 10: run it with a longer --stop-timeout, or
# stop_grace_period. See "Stopping" in docs/reliability.md.
ENTRYPOINT ["dotnet", "Ecnanib.dll"]
