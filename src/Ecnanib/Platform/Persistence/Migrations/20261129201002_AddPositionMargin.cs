using System;
using Microsoft.EntityFrameworkCore.Migrations;

#nullable disable

namespace Ecnanib.Platform.Persistence.Migrations
{
    /// <inheritdoc />
    public partial class AddPositionMargin : Migration
    {
        /// <inheritdoc />
        protected override void Up(MigrationBuilder migrationBuilder)
        {
            migrationBuilder.AddColumn<int>(
                name: "leverage",
                table: "positions",
                type: "integer",
                nullable: true);

            migrationBuilder.AddColumn<decimal>(
                name: "liquidation_price",
                table: "positions",
                type: "numeric",
                nullable: true);

            migrationBuilder.AddColumn<DateTimeOffset>(
                name: "margin_read_at",
                table: "positions",
                type: "timestamp with time zone",
                nullable: true);

            migrationBuilder.AddColumn<int>(
                name: "leverage",
                table: "orders",
                type: "integer",
                nullable: true);

            // Added by hand: the trigger of a table is no part of the model, so nothing was
            // generated for it. What watches the positions of the Futures market writes the
            // price that the exchange liquidates a position at, and when it read the margin,
            // every few minutes for every open position (FR-BIN-F5). A change of those two
            // alone is said to nobody, as one of alerted_at and funding_due_at is: the page of
            // an agent shows them the next time that it is written, with their age, and a
            // periodic read is to have no open page ask for itself again. The leverage of a
            // position is written once, with its row. See "What the database says" in
            // docs/live-updates.md.
            //
            // The columns whose change alone is said to nobody are arguments of the trigger, so
            // it is dropped and created anew with the two added to them.
            migrationBuilder.Sql("DROP TRIGGER live_signal ON positions;");

            migrationBuilder.Sql(
                """
                CREATE TRIGGER live_signal
                AFTER INSERT OR UPDATE OR DELETE ON positions
                FOR EACH ROW EXECUTE FUNCTION live_signal('Holdings', 'agent_id', 'alerted_at', 'funding_due_at', 'liquidation_price', 'margin_read_at');
                """);
        }

        /// <inheritdoc />
        protected override void Down(MigrationBuilder migrationBuilder)
        {
            // Added by hand: the trigger as AddLiveSignals left it, before the columns that it
            // names go.
            migrationBuilder.Sql("DROP TRIGGER live_signal ON positions;");

            migrationBuilder.Sql(
                """
                CREATE TRIGGER live_signal
                AFTER INSERT OR UPDATE OR DELETE ON positions
                FOR EACH ROW EXECUTE FUNCTION live_signal('Holdings', 'agent_id', 'alerted_at', 'funding_due_at');
                """);

            migrationBuilder.DropColumn(
                name: "leverage",
                table: "positions");

            migrationBuilder.DropColumn(
                name: "liquidation_price",
                table: "positions");

            migrationBuilder.DropColumn(
                name: "margin_read_at",
                table: "positions");

            migrationBuilder.DropColumn(
                name: "leverage",
                table: "orders");
        }
    }
}
